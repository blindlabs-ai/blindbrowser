//! Iterative stack-safe traversal helper for V1 layout measurement.

pub(crate) fn run_iterative_measure<Call, Frame, Res: Clone>(
    initial: Call,
    fallback: Res,
    mut step_in: impl FnMut(Call) -> Result<Res, Frame>,
    mut apply_child: impl FnMut(&mut Frame, Res),
    mut next_child: impl FnMut(&mut Frame) -> Option<Call>,
    mut finish: impl FnMut(Frame) -> Res,
) -> Res {
    let mut stack: Vec<Frame> = Vec::new();
    let mut pending: Option<Call> = Some(initial);
    let mut child_res: Option<Res> = None;
    loop {
        if let Some(call) = pending.take() {
            match step_in(call) {
                Ok(res) => child_res = Some(res),
                Err(frame) => stack.push(frame),
            }
            continue;
        }
        let Some(frame) = stack.last_mut() else {
            return child_res.unwrap_or(fallback);
        };
        if let Some(res) = child_res.take() {
            apply_child(frame, res);
        }
        if let Some(call) = next_child(frame) {
            pending = Some(call);
            continue;
        }
        let Some(done) = stack.pop() else {
            return fallback;
        };
        child_res = Some(finish(done));
    }
}
