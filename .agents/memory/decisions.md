# Project decisions

## [2026-12-27] Test on the owner's Windows machine by default

**Decision:** For development and functional testing, use the owner's Windows machine without requiring a clean VM or disposable runner, including M0.S2 replay, unless the owner explicitly decides otherwise for a particular task.
**Alternatives considered:** Require a clean Windows VM or disposable runner before the M0.S2 replay.
**Reason:** The owner explicitly prioritized working features and testing on their own machine, and reiterated that an environment requirement must not block this work.
**Consequences:** Record the actual environment and any deviation from a packaged guide; never claim clean-room, network-isolated, credential-free, or CI coverage without evidence. Use trusted local fixtures, minimize exposure of credentials and other secrets, and state residual risks. This decision does not itself authorize publication or changing separate release acceptance criteria.

## [2026-12-27] Prioritize core functionality and realistic testing

**Decision:** Prioritize implementation and verification of core features and common real-world workflows over extensive testing of rare scenarios.
**Alternatives considered:** Spend substantial time expanding tests for unlikely edge cases before progressing to core features.
**Reason:** The owner wants practical feature progress rather than disproportionate effort on scenarios unlikely to occur in their use.
**Consequences:** Choose focused checks for the changed feature and realistic usage; state coverage gaps honestly, and do not claim an existing release gate passed when its required evidence is missing. Escalate genuine material risks or conflicting mandatory requirements rather than silently omitting them.
