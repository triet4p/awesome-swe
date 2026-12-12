//! Required-field descriptions in a JSON Schema document. The caller supplies the
//! document bytes; evaluation is pure and fetches nothing. At every schema node
//! reached from the root, each name in `required` must have a same-node
//! `properties` schema whose `description` is a string with non-whitespace content
//! after trimming. Missing, blank, or wrongly typed descriptions — and boolean
//! field schemas, which cannot carry an annotation — are one finding per field,
//! identified by the canonical JSON Pointer of the field schema.
//!
//! The profile is bounded and fails closed: schema nodes are objects or booleans;
//! `$schema` is root-only draft 2020-12; `$id` is root metadata only; `$ref` is `#`
//! or a same-document pointer fragment resolving to a schema node (shared/cyclic
//! refs checked once via a canonical-pointer visited set); `$defs` entries are
//! examined only when reached; `required`/`properties` never merge across branches
//! or refs; ordinary annotations/assertions create no child scope. Anything outside
//! the profile, malformed JSON, duplicate keys, a non-unique-string `required`, an
//! unmapped name, or a broken or unsupported ref makes the artifact incomplete.

use serde::de::{self, Deserialize, Deserializer, Visitor};
use std::collections::{BTreeSet, HashSet};

/// The only accepted `$schema` value.
pub const SUPPORTED_SCHEMA_URI: &str = "https://json-schema.org/draft/2020-12/schema";
const DUPLICATE_KEY_MARKER: &str = "duplicate object key";
type Outcome = SchemaDescriptionOutcome;
type EvalResult<T> = Result<T, Outcome>;

/// Why a required field has no usable description.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DescriptionProblem {
    MissingDescription,
    BlankDescription,
    WrongTypeDescription,
    BooleanFieldSchema,
}

impl DescriptionProblem {
    pub fn as_str(&self) -> &'static str {
        // Names in variant order.
        const NAMES: &str =
            "missing-description blank-description wrong-type-description boolean-field-schema";
        NAMES
            .split_whitespace()
            .nth(*self as usize)
            .expect("variant name")
    }
}

/// One required field without a usable description. `pointer` is the canonical
/// RFC 6901 JSON Pointer of the field schema; `field` is the raw required name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DescriptionFinding {
    pub pointer: String,
    pub field: String,
    pub problem: DescriptionProblem,
}

/// Why an artifact could not be checked to completion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IncompleteKind {
    MalformedJson,
    DuplicateKey,
    UnsupportedSchemaVersion,
    InvalidSchemaShape,
    UnmappedRequired,
    BrokenRef,
    UnsupportedRef,
    UnsupportedKeyword,
}

impl IncompleteKind {
    pub fn as_str(&self) -> &'static str {
        // Names in variant order.
        const NAMES: &str = "malformed-json duplicate-key unsupported-schema-version invalid-schema-shape unmapped-required broken-ref unsupported-ref unsupported-keyword";
        NAMES
            .split_whitespace()
            .nth(*self as usize)
            .expect("variant name")
    }
}

/// Result of evaluating one schema document (only `Completed` carries findings).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchemaDescriptionOutcome {
    Completed {
        findings: Vec<DescriptionFinding>,
    },
    Incomplete {
        kind: IncompleteKind,
        pointer: String,
        detail: String,
    },
}

/// Evaluate one JSON Schema document given as bytes. Findings in a
/// `Completed` outcome are sorted by pointer, then field name.
pub fn evaluate(document: &[u8]) -> SchemaDescriptionOutcome {
    use IncompleteKind::*;
    let root = match parse(document) {
        Ok(root) => root,
        Err(outcome) => return outcome,
    };
    let mut findings = Vec::new();
    let mut visited: BTreeSet<String> = BTreeSet::new();
    let mut stack = vec![String::new()];
    while let Some(pointer) = stack.pop() {
        if !visited.insert(pointer.clone()) {
            continue;
        }
        let Some(node) = resolve_pointer(&root, &pointer) else {
            return fail(BrokenRef, &pointer, "unresolvable pointer");
        };
        if let Json::Object(_) = node {
            match process_node(node, &root, &pointer, &mut findings) {
                Ok(children) => stack.extend(children),
                Err(outcome) => return outcome,
            }
        } else if !matches!(node, Json::Bool) {
            return fail(
                InvalidSchemaShape,
                &pointer,
                "node must be object or boolean",
            );
        }
    }
    findings.sort_by(|a, b| (&a.pointer, &a.field).cmp(&(&b.pointer, &b.field)));
    SchemaDescriptionOutcome::Completed { findings }
}

fn fail(kind: IncompleteKind, pointer: &str, detail: impl Into<String>) -> Outcome {
    Outcome::Incomplete {
        kind,
        pointer: pointer.to_string(),
        detail: detail.into(),
    }
}

/// Recognized keywords as space-separated lists. Ordinary keywords
/// create no child scope; structural ones are handled explicitly.
const ORDINARY_KEYWORDS: &str = "$comment title description default deprecated readOnly writeOnly examples type enum const format maxLength minLength pattern maximum exclusiveMaximum minimum exclusiveMinimum multipleOf maxItems minItems uniqueItems maxProperties minProperties contentEncoding contentMediaType";
const STRUCTURAL_KEYWORDS: &str = "$schema $id $ref $defs properties required items prefixItems additionalProperties allOf anyOf oneOf";

fn is_recognized(keyword: &str) -> bool {
    let known = |list: &str| list.split_whitespace().any(|known| known == keyword);
    known(ORDINARY_KEYWORDS) || known(STRUCTURAL_KEYWORDS)
}

/// Minimal JSON tree rejecting duplicate object keys while parsing
/// (a plain `serde_json::Value` would silently keep the last value).
#[derive(Debug)]
enum Json {
    Null,
    Bool,
    Number,
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn as_object(&self) -> Option<&[(String, Json)]> {
        match self {
            Self::Object(entries) => Some(entries),
            _ => None,
        }
    }
    fn as_array(&self) -> Option<&[Json]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }
}

fn object_get<'a>(entries: &'a [(String, Json)], key: &str) -> Option<&'a Json> {
    entries.iter().find(|(name, _)| name == key).map(|(_, v)| v)
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct JsonVisitor;
        impl<'x> Visitor<'x> for JsonVisitor {
            type Value = Json;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Json, E> {
                Ok(Json::Bool)
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Json, E> {
                Ok(Json::Number)
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Json, E> {
                Ok(Json::Number)
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Json, E> {
                Ok(Json::Number)
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Json, E> {
                Ok(Json::String(v.to_string()))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Json, E> {
                Ok(Json::String(v))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Json, E> {
                Ok(Json::Null)
            }
            fn visit_seq<A: de::SeqAccess<'x>>(self, mut access: A) -> Result<Json, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = access.next_element()? {
                    items.push(item);
                }
                Ok(Json::Array(items))
            }
            fn visit_map<A: de::MapAccess<'x>>(self, mut access: A) -> Result<Json, A::Error> {
                let mut entries: Vec<(String, Json)> = Vec::new();
                while let Some((key, value)) = access.next_entry::<String, Json>()? {
                    if entries.iter().any(|(seen, _)| seen == &key) {
                        return Err(de::Error::custom(format!(
                            "{DUPLICATE_KEY_MARKER}: {key:?}"
                        )));
                    }
                    entries.push((key, value));
                }
                Ok(Json::Object(entries))
            }
        }
        deserializer.deserialize_any(JsonVisitor)
    }
}

fn parse(document: &[u8]) -> EvalResult<Json> {
    use IncompleteKind::*;
    let text = std::str::from_utf8(document).map_err(|_| fail(MalformedJson, "", "not UTF-8"))?;
    serde_json::from_str::<Json>(text).map_err(|error| {
        let detail = error.to_string();
        let kind = if detail.contains(DUPLICATE_KEY_MARKER) {
            DuplicateKey
        } else {
            MalformedJson
        };
        fail(kind, "", detail)
    })
}

fn escape_token(token: &str) -> String {
    token.replace('~', "~0").replace('/', "~1")
}

fn join_pointer(base: &str, token: &str) -> String {
    format!("{base}/{}", escape_token(token))
}

fn unescape_token(token: &str) -> Result<String, ()> {
    let mut out = String::with_capacity(token.len());
    let mut chars = token.chars();
    while let Some(c) = chars.next() {
        match c {
            '~' => out.push(match chars.next() {
                Some('0') => '~',
                Some('1') => '/',
                _ => return Err(()),
            }),
            _ => out.push(c),
        }
    }
    Ok(out)
}

fn pointer_from_tokens(tokens: &[String]) -> String {
    tokens
        .iter()
        .map(|token| format!("/{}", escape_token(token)))
        .collect()
}

fn parse_array_index(token: &str) -> Option<usize> {
    token
        .parse()
        .ok()
        .filter(|_| token == "0" || !token.starts_with(['+', '0']))
}

fn resolve_tokens<'a>(root: &'a Json, tokens: &[String]) -> Option<&'a Json> {
    let mut current = root;
    for token in tokens {
        current = match current {
            Json::Object(entries) => object_get(entries, token)?,
            Json::Array(items) => items.get(parse_array_index(token)?)?,
            _ => return None,
        };
    }
    Some(current)
}

fn resolve_pointer<'a>(root: &'a Json, pointer: &str) -> Option<&'a Json> {
    if pointer.is_empty() {
        return Some(root);
    }
    let tokens: Result<Vec<String>, ()> = pointer.split('/').skip(1).map(unescape_token).collect();
    resolve_tokens(root, &tokens.ok()?)
}

/// Whether `tokens` address a schema node: the value must sit in a
/// purely structural schema position reachable from the root.
fn is_schema_position(root: &Json, tokens: &[String]) -> bool {
    let mut current = root;
    let mut at_schema = true;
    for token in tokens {
        if at_schema {
            let Some(entries) = current.as_object() else {
                return false;
            };
            let Some(next) = object_get(entries, token) else {
                return false;
            };
            match token.as_str() {
                "properties" | "$defs" if next.as_object().is_some() => at_schema = false,
                "items" => {}
                "prefixItems" | "allOf" | "anyOf" | "oneOf" if next.as_array().is_some() => {
                    at_schema = false
                }
                _ => return false,
            }
            current = next;
        } else {
            let next = match current {
                Json::Object(entries) => object_get(entries, token),
                Json::Array(items) => parse_array_index(token).and_then(|i| items.get(i)),
                _ => None,
            };
            let Some(next) = next else { return false };
            current = next;
            at_schema = true;
        }
    }
    at_schema
}

fn percent_decode(fragment: &str) -> Result<String, ()> {
    let bytes = fragment.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let pair = bytes.get(index + 1..index + 3).ok_or(())?;
            let pair = std::str::from_utf8(pair).map_err(|_| ())?;
            decoded.push(u8::from_str_radix(pair, 16).map_err(|_| ())?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).map_err(|_| ())
}

/// Resolve a `$ref` to raw pointer tokens under the bounded profile:
/// only `#` and same-document pointer fragments qualify.
fn ref_tokens(reference: &str, source_pointer: &str) -> EvalResult<Vec<String>> {
    use IncompleteKind::*;
    let broken = |detail: String| fail(BrokenRef, source_pointer, detail);
    let Some(fragment) = reference.strip_prefix('#') else {
        return Err(fail(
            UnsupportedRef,
            source_pointer,
            format!("$ref {reference:?} not local"),
        ));
    };
    if fragment.chars().any(|c| c.is_control() || c == ' ') {
        return Err(broken(format!("$ref {reference:?} bad fragment")));
    }
    let pointer = percent_decode(fragment)
        .map_err(|()| broken(format!("$ref {reference:?} bad encoding")))?;
    if pointer.is_empty() {
        return Ok(Vec::new());
    }
    let Some(body) = pointer.strip_prefix('/') else {
        return Err(fail(
            UnsupportedRef,
            source_pointer,
            format!("$ref {reference:?} anchor"),
        ));
    };
    body.split('/')
        .map(|raw| {
            unescape_token(raw).map_err(|()| broken(format!("$ref {reference:?} bad escape")))
        })
        .collect()
}

fn push_schema(children: &mut Vec<String>, at: String, value: &Json) -> EvalResult<()> {
    if matches!(value, Json::Bool | Json::Object(_)) {
        children.push(at);
        return Ok(());
    }
    Err(fail(
        IncompleteKind::InvalidSchemaShape,
        &at,
        "must be a schema",
    ))
}

fn description_problem(field: &Json) -> Result<Option<DescriptionProblem>, ()> {
    use DescriptionProblem::*;
    Ok(match field {
        Json::Bool => Some(BooleanFieldSchema),
        Json::Object(entries) => match object_get(entries, "description") {
            None => Some(MissingDescription),
            Some(Json::String(text)) if text.trim().is_empty() => Some(BlankDescription),
            Some(Json::String(_)) => None,
            Some(_) => Some(WrongTypeDescription),
        },
        _ => return Err(()),
    })
}

fn process_node(
    node: &Json,
    root: &Json,
    pointer: &str,
    findings: &mut Vec<DescriptionFinding>,
) -> EvalResult<Vec<String>> {
    use IncompleteKind::*;
    let entries = node.as_object().expect("object node");
    let shape = |at: String, detail: &str| fail(InvalidSchemaShape, &at, detail);

    let props_at = join_pointer(pointer, "properties");
    for (keyword, _) in entries {
        if !is_recognized(keyword) {
            return Err(fail(UnsupportedKeyword, pointer, format!("{keyword:?}")));
        }
    }
    for keyword in ["$schema", "$id"] {
        let Some(value) = object_get(entries, keyword) else {
            continue;
        };
        let at = join_pointer(pointer, keyword);
        if !pointer.is_empty() {
            return Err(shape(at, "root-only keyword"));
        }
        match keyword {
            "$schema" if value.as_str() != Some(SUPPORTED_SCHEMA_URI) => {
                return Err(fail(
                    UnsupportedSchemaVersion,
                    pointer,
                    "want draft 2020-12",
                ));
            }
            "$id" if value.as_str().is_none() => {
                return Err(shape(at, "$id must be a string"));
            }
            _ => {}
        }
    }

    let mut properties = None;
    if let Some(value) = object_get(entries, "properties") {
        let object = value
            .as_object()
            .ok_or_else(|| shape(props_at.clone(), "properties must be object"));
        properties = Some(object?);
    }

    if let Some(required) = object_get(entries, "required") {
        let required_at = join_pointer(pointer, "required");
        let Some(names) = required.as_array() else {
            return Err(shape(required_at, "required must be strings"));
        };
        let mut seen: HashSet<&str> = HashSet::new();
        for name in names {
            let Some(name) = name.as_str() else {
                return Err(shape(required_at.clone(), "required must be strings"));
            };
            if !seen.insert(name) {
                return Err(fail(
                    InvalidSchemaShape,
                    &required_at,
                    format!("dup {name:?}"),
                ));
            }
        }
        for name in names {
            let name = name.as_str().expect("validated above");
            let Some(field_schema) = properties.and_then(|props| object_get(props, name)) else {
                return Err(fail(
                    UnmappedRequired,
                    pointer,
                    format!("{name:?} unmapped"),
                ));
            };
            let field_pointer = join_pointer(&props_at, name);
            let problem = description_problem(field_schema)
                .map_err(|()| shape(field_pointer.clone(), "field schema invalid"))?;
            if let Some(problem) = problem {
                findings.push(DescriptionFinding {
                    pointer: field_pointer,
                    field: name.to_string(),
                    problem,
                });
            }
        }
    }

    let mut children: Vec<String> = Vec::new();
    if let Some(props) = properties {
        for (name, schema) in props {
            push_schema(&mut children, join_pointer(&props_at, name), schema)?;
        }
    }
    if let Some(items) = object_get(entries, "items") {
        push_schema(&mut children, join_pointer(pointer, "items"), items)?;
    }
    for keyword in ["prefixItems", "allOf", "anyOf", "oneOf"] {
        let Some(value) = object_get(entries, keyword) else {
            continue;
        };
        let non_empty = keyword != "prefixItems";
        let at = join_pointer(pointer, keyword);
        let items = value
            .as_array()
            .filter(|items| !non_empty || !items.is_empty());
        let Some(items) = items else {
            return Err(fail(InvalidSchemaShape, &at, format!("{keyword} bad")));
        };
        for (index, item) in items.iter().enumerate() {
            push_schema(&mut children, join_pointer(&at, &index.to_string()), item)?;
        }
    }
    let additional_at = join_pointer(pointer, "additionalProperties");
    match object_get(entries, "additionalProperties") {
        None | Some(Json::Bool) => {}
        Some(Json::Object(_)) => return Err(shape(additional_at, "object unsupported")),
        Some(_) => return Err(shape(additional_at, "must be boolean")),
    }
    if let Some(defs) = object_get(entries, "$defs")
        && defs.as_object().is_none()
    {
        return Err(shape(
            join_pointer(pointer, "$defs"),
            "$defs must be object",
        ));
    }
    if let Some(reference) = object_get(entries, "$ref") {
        let Some(reference) = reference.as_str() else {
            return Err(fail(
                BrokenRef,
                &join_pointer(pointer, "$ref"),
                "$ref must be string",
            ));
        };
        let tokens = ref_tokens(reference, pointer)?;
        if resolve_tokens(root, &tokens).is_none() || !is_schema_position(root, &tokens) {
            return Err(fail(
                BrokenRef,
                pointer,
                format!("{reference:?} unresolvable"),
            ));
        }
        children.push(pointer_from_tokens(&tokens));
    }
    Ok(children)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn completed(document: &str) -> Vec<DescriptionFinding> {
        match evaluate(document.as_bytes()) {
            SchemaDescriptionOutcome::Completed { findings } => findings,
            other => panic!("expected completed, got {other:?}"),
        }
    }

    fn expect_kind(document: &str, kind: IncompleteKind) {
        match evaluate(document.as_bytes()) {
            SchemaDescriptionOutcome::Incomplete { kind: got, .. } => {
                assert_eq!(got, kind, "{document}")
            }
            other => panic!("expected {kind:?} for {document}, got {other:?}"),
        }
    }

    fn expect_pointers(document: &str, expected: &[&str]) {
        let got: Vec<String> = completed(document)
            .iter()
            .map(|f| f.pointer.clone())
            .collect();
        let want: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
        assert_eq!(got, want, "{document}");
    }

    #[test]
    fn description_problems_are_one_finding_each() {
        let doc = r##"{"properties":{"a":{},"b":{"description":""},"c":{"description":" \t\n "},"d":{"description":12},"e":{"description":null},"f":{"description":["x"]},"g":true,"h":false,"i":{"description":"   "}},"required":["a","b","c","d","e","f","g","h","i"]}"##;
        let got: Vec<String> = completed(doc)
            .iter()
            .map(|f| format!("{}:{:?}", f.field, f.problem))
            .collect();
        let want = "a:MissingDescription,b:BlankDescription,c:BlankDescription,d:WrongTypeDescription,e:WrongTypeDescription,f:WrongTypeDescription,g:BooleanFieldSchema,h:BooleanFieldSchema,i:BlankDescription";
        assert_eq!(got.join(","), want);
        for good in [
            r##"{"properties":{"code":{"description":"The code."}},"required":["code"]}"##,
            r##"{"properties":{"code":{"description":"  padded  "}},"required":["code"]}"##,
        ] {
            assert!(completed(good).is_empty());
        }
        let escaping = r##"{"properties":{"z":{},"a/b":{},"c~d":{"description":" "},"":{}},"required":["z","a/b","c~d",""]}"##;
        let got: Vec<String> = completed(escaping)
            .iter()
            .map(|f| f.pointer.clone())
            .collect();
        assert_eq!(
            got.join(" "),
            "/properties/ /properties/a~1b /properties/c~0d /properties/z"
        );
    }

    #[test]
    fn child_scopes_and_branches_never_merge() {
        let parent = r##"{"properties":{"parent":{"properties":{"inner":{}},"required":["inner"]}},"required":[]}"##;
        expect_pointers(parent, &["/properties/parent/properties/inner"]);
        let items = r##"{"items":{"properties":{"v":{}},"required":["v"]}}"##;
        expect_pointers(items, &["/items/properties/v"]);
        let prefix = r##"{"prefixItems":[true,{"properties":{"x":{}},"required":["x"]}]}"##;
        expect_pointers(prefix, &["/prefixItems/1/properties/x"]);
        let clean = r##"{"anyOf":[{"properties":{"a":{"description":"ok"}},"required":["a"]},{"properties":{"a":{}}}] }"##;
        assert!(completed(clean.trim()).is_empty());
        let gap = r##"{"allOf":[{"properties":{"a":{"description":"ok"}}},{"properties":{"a":{}},"required":["a"]}]}"##;
        expect_pointers(gap, &["/allOf/1/properties/a"]);
        let one = r##"{"oneOf":[{"properties":{"a":{}},"required":["a"]},true]}"##;
        expect_pointers(one, &["/oneOf/0/properties/a"]);
        // Target/owner descriptions do not replace the field
        // annotation; a sibling description on the $ref node does.
        let doc = r##"{"$defs":{"Payload":{"description":"target","properties":{"code":{}},"required":["code"]}},"properties":{"good":{"$ref":"#/$defs/Payload","description":"value"},"bad":{"$ref":"#/$defs/Payload"}},"required":["good","bad"]}"##;
        expect_pointers(doc, &["/$defs/Payload/properties/code", "/properties/bad"]);
        let cyclic = r##"{"$defs":{"Node":{"properties":{"code":{},"child":{"$ref":"#/$defs/Node","description":"next"}},"required":["code","child"]}},"properties":{"root":{"$ref":"#/$defs/Node","description":"r"}},"required":["root"]}"##;
        expect_pointers(cyclic, &["/$defs/Node/properties/code"]);
        let self_root =
            r##"{"$ref":"#","properties":{"a":{"description":"ok"}},"required":["a"]}"##;
        assert!(completed(self_root).is_empty());
        let flag = r##"{"$defs":{"Flag":false},"properties":{"described":{"$ref":"#/$defs/Flag","description":"a flag"},"bare":{"$ref":"#/$defs/Flag"}},"required":["described","bare"]}"##;
        expect_pointers(flag, &["/properties/bare"]);
        // Percent-decoding precedes pointer unescaping.
        for reference in ["#/$defs/A~1B", "#/%24defs/A%7E1B"] {
            let doc = format!(
                r##"{{"$defs":{{"A/B":{{"properties":{{"code":{{}}}},"required":["code"]}}}},"properties":{{"v":{{"$ref":{reference:?},"description":"value"}}}},"required":["v"]}}"##
            );
            expect_pointers(&doc, &["/$defs/A~1B/properties/code"]);
        }
    }

    #[test]
    fn unreached_defs_annotations_and_ordinary_keywords() {
        let doc = r##"{"$defs":{"Bad":{"not":{},"properties":{"x":{}},"required":["x"]}},"default":{"required":["x"]},"examples":[{"$ref":"https://example.com/x"}],"properties":{"a":{"description":"ok","default":{"required":["z"]}}},"required":["a"]}"##;
        assert!(completed(doc).is_empty());
        let ordinary = r##"{"$comment":"n","title":"Payload","type":["object","null"],"minProperties":1,"properties":{"name":{"type":"string","description":"ok","minLength":1,"pattern":"^a","format":"date-time","examples":["a"],"readOnly":true},"count":{"type":"integer","minimum":0,"multipleOf":2,"description":"ok"}},"required":["name","count"]}"##;
        assert!(completed(ordinary).is_empty());
        let reached = r##"{"$defs":{"Bad":{"not":{}}},"properties":{"v":{"$ref":"#/$defs/Bad","description":"v"}},"required":["v"]}"##;
        match evaluate(reached.as_bytes()) {
            SchemaDescriptionOutcome::Incomplete { kind, pointer, .. } => {
                assert_eq!(
                    (kind, pointer.as_str()),
                    (IncompleteKind::UnsupportedKeyword, "/$defs/Bad")
                );
            }
            other => panic!("expected incomplete, got {other:?}"),
        }
    }

    #[test]
    fn profile_schema_version_id_and_additional_properties() {
        let ok = r##"{"$schema":"https://json-schema.org/draft/2020-12/schema","$id":"https://example.com/r","additionalProperties":false}"##;
        assert!(completed(ok).is_empty());
        assert!(completed("true").is_empty() && completed("false").is_empty());
        for doc in [
            r##"{"$schema":"http://json-schema.org/draft-07/schema#"}"##,
            r##"{"$schema":12}"##,
        ] {
            expect_kind(doc, IncompleteKind::UnsupportedSchemaVersion);
        }
        for doc in [
            r##"{"properties":{"v":{"$schema":"https://json-schema.org/draft/2020-12/schema"}}}"##,
            r##"{"properties":{"v":{"$id":"nested"}}}"##,
            r##"{"$id":12}"##,
            r##"{"additionalProperties":{"type":"string"}}"##,
            r##"{"additionalProperties":"no"}"##,
        ] {
            expect_kind(doc, IncompleteKind::InvalidSchemaShape);
        }
        for doc in ["", " ", "{", "{} {}", "[1,]", "\"open"] {
            expect_kind(doc, IncompleteKind::MalformedJson);
        }
        match evaluate(&[0xff, 0xfe]) {
            SchemaDescriptionOutcome::Incomplete { kind, .. } => {
                assert_eq!(kind, IncompleteKind::MalformedJson)
            }
            other => panic!("expected incomplete, got {other:?}"),
        }
        for doc in [
            r##"{"description":"a","description":"b"}"##,
            r##"{"properties":{"a":{},"a":{}}}"##,
            r##"{"default":{"x":1,"x":2}}"##,
        ] {
            expect_kind(doc, IncompleteKind::DuplicateKey);
        }
    }

    #[test]
    fn required_shape_and_unmapped_names_fail_closed() {
        for doc in [
            r##"{"properties":{"a":{}},"required":"a"}"##,
            r##"{"properties":{"a":{}},"required":[1]}"##,
            r##"{"properties":{"a":{}},"required":["a","a"]}"##,
            r##"{"properties":[],"required":[]}"##,
            r##"{"properties":{"a":"s"},"required":["a"]}"##,
            r##"{"properties":{"a":null},"required":["a"]}"##,
        ] {
            expect_kind(doc, IncompleteKind::InvalidSchemaShape);
        }
        // Unmapped names are incomplete; a $ref target never
        // supplies the same-node properties entry.
        for doc in [
            r##"{"required":["ghost"]}"##,
            r##"{"properties":{},"required":["ghost"]}"##,
            r##"{"$defs":{"T":{"properties":{"a":{"description":"ok"}},"required":["a"]}},"$ref":"#/$defs/T","required":["a"]}"##,
        ] {
            expect_kind(doc, IncompleteKind::UnmappedRequired);
        }
        for doc in [
            r##"{"$ref":"#/$defs/Missing"}"##,
            r##"{"$ref":"#/nope/deep"}"##,
            r##"{"$ref":"#/properties"}"##,
            r##"{"$ref":"#/readOnly","readOnly":true}"##,
            r##"{"$ref":"#/$defs/A~2B"}"##,
            r##"{"$ref":"#/$defs/A~"}"##,
            r##"{"$ref":"#/$defs/%zz"}"##,
            r##"{"$ref":"#/$defs/%ff"}"##,
            r##"{"$ref":"#/prefixItems/01","prefixItems":[true,true]}"##,
            r##"{"$ref":"#/prefixItems/-","prefixItems":[true]}"##,
            r##"{"$ref":12}"##,
            r##"{"$ref":"#/$defs","$defs":{"x":42}}"##,
        ] {
            expect_kind(doc, IncompleteKind::BrokenRef);
        }
        for doc in [
            r##"{"$ref":"https://example.com/s.json"}"##,
            r##"{"$ref":"other.json#/$defs/X"}"##,
            r##"{"$ref":"#Payload"}"##,
            r##"{"$ref":""}"##,
        ] {
            expect_kind(doc, IncompleteKind::UnsupportedRef);
        }
    }

    #[test]
    fn out_of_profile_keywords_and_containers_are_incomplete() {
        for doc in [
            r##"{"not":{}}"##,
            r##"{"if":{},"then":{}}"##,
            r##"{"patternProperties":{"^x":{}}}"##,
            r##"{"dependentRequired":{"a":["b"]}}"##,
            r##"{"dependentSchemas":{"a":{}}}"##,
            r##"{"definitions":{"X":{}}}"##,
            r##"{"propertyNames":{"maxLength":3}}"##,
            r##"{"contains":{"type":"string"}}"##,
            r##"{"frobnicate":1}"##,
            r##"{"properties":{"v":{"$dynamicRef":"#foo"}}}"##,
            r##"{"properties":{"v":{"$anchor":"here"}}}"##,
        ] {
            expect_kind(doc, IncompleteKind::UnsupportedKeyword);
        }
        for doc in [
            "12",
            "\"text\"",
            "[]",
            "null",
            r##"{"items":[{}]}"##,
            r##"{"items":"schema"}"##,
            r##"{"prefixItems":{}}"##,
            r##"{"allOf":[]}"##,
            r##"{"anyOf":"x"}"##,
            r##"{"oneOf":[42]}"##,
            r##"{"$defs":[]}"##,
        ] {
            expect_kind(doc, IncompleteKind::InvalidSchemaShape);
        }
    }
}
