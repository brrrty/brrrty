//! nanoid (3.1 to 5) cuts its ids from a pool of random bytes it fills for 128
//! of them, so an id's bytes depend on the ids made before it. Brrrty's Node
//! worker gives each id bytes of its own (`withoutPool` in `main.mjs`). Here
//! the installed files get the same edit, so 11ty's build runs the same code.
//! Editing the files rather than the loader: a load hook in 11ty's process
//! breaks sites that add a loader of their own.

use std::fs;
use std::io;
use std::path::Path;

/// The line that fills the pool: only a nanoid that has it is edited.
const FILLS: &str = "pool = Buffer.allocUnsafe(bytes * POOL_SIZE_MULTIPLIER)\n";

/// What is written and what it becomes, of the same length, as the worker does it.
const EDITS: [(&str, &str); 2] = [
    (
        "POOL_SIZE_MULTIPLIER = 128\n",
        "POOL_SIZE_MULTIPLIER = 1  \n",
    ),
    (
        "if (!pool || pool.length < bytes) {",
        "if (true  || pool.length < bytes) {",
    ),
];

/// `source` with no pool, or `None` when it isn't a nanoid with one.
fn without_pool(source: &str) -> Option<String> {
    let once = |text: &str| source.matches(text).count() == 1;
    if !once(FILLS) || !EDITS.iter().all(|(written, _)| once(written)) {
        return None;
    }
    Some(EDITS.iter().fold(source.to_string(), |text, (from, to)| {
        text.replace(from, to)
    }))
}

/// Takes the pool out of every nanoid installed under `tree`, pnpm's and
/// nested ones too. Links aren't followed: they can lead out of the tree, and
/// what they name inside it is found by itself.
pub fn remove_pools(tree: &Path) -> io::Result<()> {
    for entry in fs::read_dir(tree)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() || entry.file_name() == ".git" {
            continue;
        }
        let dir = entry.path();
        if entry.file_name() == "nanoid" && tree.ends_with("node_modules") {
            for name in ["index.js", "index.cjs"] {
                let file = dir.join(name);
                if !fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
                    continue;
                }
                let source = fs::read(&file)?;
                if let Some(edited) = std::str::from_utf8(&source).ok().and_then(without_pool) {
                    // A new file: the old one can be a hard link into a package
                    // manager's store or the clone.
                    fs::remove_file(&file)?;
                    fs::write(&file, edited)?;
                }
            }
        }
        remove_pools(&dir)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::seeded_node;

    /// A CommonJS nanoid with a pool.
    const NANOID: &str = "const crypto = require('crypto');\n\
        const POOL_SIZE_MULTIPLIER = 128\n\
        let pool, poolOffset;\n\
        module.exports = (bytes = 8) => {\n\
          if (!pool || pool.length < bytes) {\n\
            pool = Buffer.allocUnsafe(bytes * POOL_SIZE_MULTIPLIER)\n\
            crypto.randomFillSync(pool); poolOffset = 0;\n\
          } else if (poolOffset + bytes > pool.length) {\n\
            crypto.randomFillSync(pool); poolOffset = 0;\n\
          }\n\
          poolOffset += bytes;\n\
          return pool.subarray(poolOffset - bytes, poolOffset).toString('hex');\n\
        };\n";

    #[test]
    fn the_worker_makes_the_same_edit() {
        let worker = include_str!("../../crates/brrrty-node/src/worker/main.mjs");
        for (from, to) in EDITS {
            assert_eq!(from.len(), to.len());
            let line = format!("[{from:?}, {to:?}],");
            assert!(worker.contains(&line), "{line}");
        }
        assert!(worker.contains(&format!("once({FILLS:?})")));
    }

    #[test]
    fn ids_follow_the_place_that_asks_for_them() {
        let dir = tempfile::tempdir().unwrap();
        let nanoid = dir.path().join("node_modules/nanoid");
        fs::create_dir_all(&nanoid).unwrap();
        fs::write(nanoid.join("index.js"), NANOID).unwrap();
        for name in ["a", "b"] {
            fs::write(
                dir.path().join(format!("{name}.js")),
                format!("exports.{name} = () => require('nanoid')();\n"),
            )
            .unwrap();
        }
        let alone = "console.log(require('./a.js').a())";
        let second = "require('./b.js').b(); console.log(require('./a.js').a())";
        let draws = || {
            (
                seeded_node(dir.path(), alone),
                seeded_node(dir.path(), second),
            )
        };
        let (a, b) = draws();
        assert_ne!(a, b, "the pool is there to take out");
        remove_pools(dir.path()).unwrap();
        let (a, b) = draws();
        assert_eq!(a, b);
    }

    #[test]
    fn every_installed_copy_is_edited_and_nothing_it_is_linked_to() {
        let dir = tempfile::tempdir().unwrap();
        let (tree, store) = (dir.path().join("tree"), dir.path().join("store.js"));
        fs::write(&store, NANOID).unwrap();
        let outside = dir.path().join("outside/node_modules/nanoid");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("index.js"), NANOID).unwrap();

        let pnpm = tree.join("node_modules/.pnpm/nanoid@5.0.0/node_modules/nanoid");
        let nested = tree.join("packages/site/node_modules/postcss/node_modules/nanoid");
        let own = tree.join("src/nanoid");
        for copy in [&pnpm, &nested, &own] {
            fs::create_dir_all(copy).unwrap();
        }
        fs::hard_link(&store, pnpm.join("index.js")).unwrap();
        fs::write(nested.join("index.cjs"), NANOID).unwrap();
        // The site's own folder, and a nanoid with no pool, stay.
        fs::write(own.join("index.js"), NANOID).unwrap();
        fs::write(nested.join("index.js"), "module.exports = 6;\n").unwrap();
        std::os::unix::fs::symlink(dir.path().join("outside"), tree.join("link")).unwrap();

        remove_pools(&tree).unwrap();
        let text = |file: &Path| fs::read_to_string(file).unwrap();
        let edited = without_pool(NANOID).unwrap();
        assert_eq!(text(&pnpm.join("index.js")), edited);
        assert_eq!(text(&nested.join("index.cjs")), edited);
        assert_eq!(text(&nested.join("index.js")), "module.exports = 6;\n");
        for kept in [&store, &outside.join("index.js"), &own.join("index.js")] {
            assert_eq!(text(kept), NANOID);
        }
    }
}
