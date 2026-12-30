# Supervised Task Trees

## Default sub-agent profiles

| Profile | Role |
|---|---|
| **Reviewer** | Leaf for code/safety review. |
| **Test planner** (`tester`) | Leaf for test design and verification planning. |
| **Coordinator** | Delegates to leaves and collects results before returning. |

Leaves cannot gain delegation. Reusing a profile already in the current ancestry is rejected.

## Default limits

| Setting | Default | Allowed values / enforcement |
|---|---|---|
| `max_agent_depth` | 2 | 1–3; root=0, child=1, grandchild=2 |
| `max_delegations` | 16 | 1–64 tasks for the whole root turn |
| `max_concurrent_tasks` | 8 | 1–32 live model sessions |
| `task_timeout_secs` | 300 | 10–1800; root turn deadline |
| `stall_timeout_secs` | 150 | 15–600 without agent activity |
| `max_steps` | 2000 | 1–10000 model rounds |
| `max_output_tokens` | 4096 | 256–16384 completion tokens |
| `generated_tools` | true | Pure interpreted transformations only |
| `toolkit` | true | The 100 extra host tools |
| `toolkit_groups` | all | Empty means every group |
