# Lessons learned

## [2026-12-27] A VM requirement blocked testing despite the owner's host-testing decision

**Symptom:** M0.S2 replay was treated as blocked on a Windows VM after the owner had said to test on their own machine without one.
**Root cause:** The earlier host-testing decision was constrained to the first M0 measurement in the plan, and the packaged guide required isolation; the coordinator treated those constraints as overriding the owner's continuing preference instead of recording the conflict and aligning the work with the owner.
**Fix / workaround:** The owner reiterated host testing for M0.S2; run functional tests on the Windows host and explicitly record the actual environment and the guide deviation.
**Watch out for:** Do not manufacture clean-environment or network-isolation claims, expose secrets, or silently treat host evidence as satisfying a separate clean-runner release requirement. A safety constraint in a distributed guide remains visible even when the owner authorizes a local deviation.

## [2026-12-27] Git line-ending normalization can break byte-exact checkpoints

**Symptom:** A reviewed Windows worktree contained CRLF bytes, while `core.autocrlf` committed LF blobs; Git reported no content diff but the committed bytes differed from the reviewed snapshot.
**Root cause:** The fallback review manifest binds raw worktree SHA-256, while Git applies line-ending normalization when writing blobs.
**Fix / workaround:** Normalize the affected task-owned files to the committed LF bytes, verify formatting, obtain a fresh review, and check each reviewed raw hash against its committed blob before recognizing the checkpoint.
**Watch out for:** Git clean status or logically equivalent text is not proof of raw-byte identity; avoid silently carrying a PASS across normalization.
