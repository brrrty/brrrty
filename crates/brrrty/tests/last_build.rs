//! `brrrty build` is over when its one build is: it doesn't first free all the pages' data, which
//! took over a second on a site whose pages each hold a large computed value (brrrty#1211).

use std::fs;
use std::process::Command;

#[test]
fn a_build_does_not_free_the_pages_data_before_the_process_ends() {
    let t = tempfile::tempdir().unwrap();
    for i in 0..3 {
        fs::write(
            t.path().join(format!("p{i}.md")),
            format!("---\ntitle: Page {i}\n---\n{{{{ title }}}}\n"),
        )
        .unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let log = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{log}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/p2/index.html")).unwrap(),
        "<p>Page 2</p>\n"
    );
    assert!(
        log.contains("the data of 3 pages is left for the process to end with"),
        "{log}"
    );
}
