//! Support code for the `brrrty` command line tool.

pub mod bug;
pub mod cleanup;
pub mod doctor;
pub mod init;
pub mod js_config;
pub mod options;
pub mod order_record;
pub mod report;
pub mod serve;

pub use bug::issue_url;

/// 11ty's own markdown-it as the version of 11ty the site of `opts` is on sets it up.
pub fn eleventy_markdown(opts: &brrrty_core::BuildOptions) -> brrrty_markdown::MarkdownIt {
    let root = opts.root_dir().unwrap_or_else(|_| opts.root.clone());
    brrrty_markdown::MarkdownIt::with_indented_code(
        !brrrty_js::eleventy_version(&root).disables_indented_code(),
    )
}
