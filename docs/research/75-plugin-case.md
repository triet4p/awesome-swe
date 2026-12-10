# 75 — Khi nào một plugin xuất hiện (worked example)

Bổ trợ `70`. Mục tiêu: trả lời "core là gì, plugin là gì" bằng một ca cụ thể, có incident thật.

## 1. Điều kiện để plugin tồn tại

Plugin xuất hiện ở giao của **ba** điều kiện:

1. **Observable** — convention phán được trên text/structure của repo (nếu cần semantic sâu như type narrowing hay call graph: built-in, không phải plugin).
2. **Project/framework-specific** — catalog không diễn đạt được mà không làm bẩn mọi repo khác.
3. **Có incident thật** — một regression đã lọt qua gate hiện có. Không phải "nghe hay hay".

Nếu thiếu (1) ⇒ skill, không gate. Thiếu (2) ⇒ built-in/adapter. Thiếu (3) ⇒ chưa viết.

## 2. Ca cụ thể

Repo: `acme/agent` (Python). Convention của team:

- Mọi tool cho agent là class gắn `@tool(name="...")`.
- Tool được discover từ `acme/tools/__init__.py:TOOLS`.
- `name` phải duy nhất toàn repo, snake_case.
- Mọi tool phải xuất hiện trong `docs/tools.md` (generated).

**Incident:** một agent thêm tool `web_search` trùng tên với tool cũ. `TOOLS` là dict, entry sau ghi đè entry trước. Không test nào đỏ, ruff/pyright sạch, PR merge, tool cũ biến mất khỏi runtime 3 ngày.

Vì sao không dùng thứ khác:

| Lựa chọn | Vì sao không |
|---|---|
| skill/prompt | convention deterministic, đo được ⇒ phải là code, không phải lời |
| ruff rule mới | rule thuộc về `@tool` + `TOOLS`, không thuộc về Python |
| built-in catalog | chỉ repo này có `@tool`; đưa vào catalog làm bẩn mọi repo |
| test thường | test chỉ chạy khi ai đó nhớ viết; đây là invariant của repo, không phải của một module |

## 3. Core vs plugin

| | Core (`aw-swe`) | Plugin (`.swe/plugins/acme-tools/`) |
|---|---|---|
| Biết gì | repo, diff, changed set, scope, policy, catalog | `@tool`, `TOOLS`, `docs/tools.md` |
| Sở hữu | Context, Finding/Run model, exit code, baseline, precedence, suppression ledger, counters, scheduling, report | predicate + rule records + fixtures |
| Không bao giờ biết | `@tool` là gì | file nào đã đổi, ai được phép đổi |

**Test của boundary:** nếu xoá plugin, core vẫn build và chạy y nguyên. Nếu core phải thêm một field chỉ để phục vụ plugin này, boundary đang sai.

## 4. Plugin gồm những gì

```
.swe/plugins/acme-tools/
├─ plugin.toml
├─ rules/
│  ├─ LOCAL-001.toml      # duplicate name
│  ├─ LOCAL-002.toml      # not registered in TOOLS
│  └─ LOCAL-003.toml      # missing from docs/tools.md
├─ checks.py
└─ fixtures/              # optional, chạy bằng `aw-swe plugin test`
   ├─ red/
   └─ green/
```

`plugin.toml`:

```toml
name = "acme-tools"
protocol = 1
command = ["python", "checks.py"]
rules = ["rules/LOCAL-001.toml", "rules/LOCAL-002.toml", "rules/LOCAL-003.toml"]
applies = ["acme/tools/**", "docs/tools.md"]   # toàn bộ contract surface
timeout_ms = 3000
```

`applies` phải phủ **toàn bộ** bề mặt contract: sửa `TOOLS` cũng phải chạy check,
không chỉ sửa file tool. Đây là lỗi tích hợp phổ biến nhất.

`rules/LOCAL-001.toml` (do plugin ship, host load):

```toml
id = "LOCAL-001"
kind = "hard"
claim = "tool name phải duy nhất trong repo"
verdict = "code"
bypass = ["đổi tên nhưng vẫn trùng sau normalize"]
```

Host namespace thành `local/acme-tools/LOCAL-001`.

`checks.py` — chỉ là đọc context, trả findings (sketch):

```python
import json, re, sys, pathlib

ctx = json.load(sys.stdin)
root = pathlib.Path(ctx["repo"])
out, runs = [], []

def add(rule, loc, msg, expected):
    out.append({
        "rule": f"local/acme-tools/{rule}",
        "severity": "error",
        "locations": [{"role": "primary", "path": loc[0], "span": [loc[1], loc[1]]}],
        "evidence": {"observed": msg, "expected": expected},
        "message": msg,
        "remediation": {"action": "rename or register the tool", "verify": "aw-swe check --changed"},
    })

seen = {}
for f in ctx["changed"]:
    if f["path"].startswith("acme/tools/") and f["path"].endswith(".py"):
        for i, line in enumerate((root / f["path"]).read_text().splitlines(), 1):
            m = re.search(r'@tool\(\s*name\s*=\s*"([^"]+)"', line)
            if m:
                seen.setdefault(m.group(1), []).append((f["path"], i))

for name, locs in seen.items():
    if len(locs) > 1:
        add("LOCAL-001", locs[0], f"duplicate tool name {name}", "unique name")

runs.append({"rule": "local/acme-tools/LOCAL-001", "status": "completed",
             "covered": [f["path"] for f in ctx["changed"]]})
print(json.dumps({"findings": out, "runs": runs}))
```

Khoảng 30 dòng, không build Rust, không import gì của host.

## 5. Tích hợp — 7 bước host làm

1. **Discovery** — scan `.swe/plugins/*/plugin.toml`. Không registry, không network.
2. **Load từ base ref** — plugin là protected input. PR thêm plugin chỉ để bless chính nó ⇒
   không có hiệu lực trong lần chạy đó.
3. **Register rules** — namespace `local/<name>/<id>`; collision với catalog ⇒ `doctor` fail.
   Rule của plugin trở thành rule hạng nhất: xuất hiện trong `aw-swe explain`, `docs/rules/`, counters.
4. **Plan** — host tính changed set, giao `files[]` cho path khớp `applies`. Plugin không tự
   quyết "cái gì đã đổi".
5. **Run** — spawn với timeout, cwd = repo. Output validate theo schema; lỗi ⇒ exit 2.
6. **Merge** — finding đi qua đúng pipeline như ruff: precedence, baseline, suppression,
   dedupe, sort. Agent không phân biệt được plugin với built-in.
7. **Report** — `runs[]` ghi `completed` / `skipped(reason)` / `timeout`. Rule đã bind mà thiếu
   run ⇒ exit 2.

## 6. Suppression thuộc host, không thuộc plugin

Plugin không định nghĩa cú pháp suppress. Host sở hữu:

```python
# aw-swe: ignore local/acme-tools/LOCAL-001 reason="legacy alias, remove in Q3" expires=2027-03
```

Vì host sở hữu, nó đếm được: rule nào bị lách, bao nhiêu lần, quá hạn chưa. Nếu plugin tự
định nghĩa suppression, counters mất nghĩa.

## 7. Vòng đời

```
incident → rule (red fixture) → plugin (0 build Rust) → counters
                                                        ├─ fire đều, ổn định, repo thứ 2 dùng ⇒ promote lên catalog/built-in
                                                        └─ không fire trong K run ⇒ retire
```

Promotion không phải mục tiêu. Plugin sống lâu ở local là bình thường; nó chỉ được promote khi
**repo thứ hai** cần cùng contract.

## 8. Anti-pattern

- Plugin cần 1000 dòng ⇒ convention quá mơ hồ, viết lại thành rule rõ hơn.
- Plugin đọc cả repo mỗi lần chạy ⇒ dùng `files[]`; nếu vẫn cần, đó là built-in.
- Plugin emit finding cho rule không khai báo ⇒ host từ chối.
- Plugin tự quyết pass/fail ⇒ nó đã chiếm quyền của policy engine.
- Plugin dùng cho thứ ruff/clippy đã làm ⇒ tắt plugin, bật native rule.
