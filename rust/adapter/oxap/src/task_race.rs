use oxap_tools::jobs::{Cause, Status, Task};

use crate::session::started_row;

#[test]
fn a_task_that_ends_before_it_is_announced_starts_as_running_without_a_cause() {
    let task = Task {
        task_id: "t".into(),
        tool_call_id: "call-shell".into(),
        status: Status::Completed,
        cause: Some(Cause::Finished),
        ended_order: 1,
    };
    let row = started_row(&task, "r".into());
    assert_eq!(row.status, "running");
    assert_eq!(row.cause, "");
    assert_eq!(row.tool_call_id, "call-shell");
    assert_eq!(row.run_id, Some("r".into()));
}
