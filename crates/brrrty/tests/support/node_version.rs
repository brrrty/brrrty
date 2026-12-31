//! For a test that needs more than the oldest Node Brrrty runs on.

/// Whether the Node the tests run with is older than `major.minor`. The test then returns, saying
/// `why` it can't run there.
pub fn older_than(major: u32, minor: u32, why: &str) -> bool {
    let Ok(node) = brrrty_node::find_node(None) else {
        return false;
    };
    let older = (node.version.0, node.version.1) < (major, minor);
    if older {
        let version = node.version_text();
        eprintln!("skipped on Node {version}, which needs {major}.{minor}: {why}");
    }
    older
}
