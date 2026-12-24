# whosmailing-engine / tests / attachments

The step-6 attachments pass against the fake Gmail with the generator's ground truth, one test binary
(`cargo test -p whosmailing-engine --test attachments`; `main.rs` declares the modules, the shared rig is `rig.rs` on top of
`../common`). Spec: `docs/specs/06-attachments.md` (working notes, not published).

| File | Content |
|---|---|
| `e2e.rs` | scan then pass equals the ground truth, I27, up to date, no structure command from a scan or a sync |
| `bisect.rs`, `hostile.rs`, `budget.rs`, `fallbacks.rs`, `rescan.rs`, `resume.rs`, `sync_interplay.rs` | the suites named by the files |
| `qa_step6.rs` | QA step 6 (`attachments qa_step6::`, `make qa-step6`): see the row in [`../README.md`](../README.md) |
