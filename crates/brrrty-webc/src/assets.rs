//! A port of `@11ty/webc`'s `AssetManager`: the CSS and JS a render hoisted
//! out of its components, grouped into buckets and ordered by the component
//! graph.

use std::collections::{BTreeMap, HashMap};

use crate::graph::DepGraph;

type Buckets = Vec<(String, Vec<String>)>;
type Bundles = (
    Vec<String>,
    Vec<String>,
    BTreeMap<String, BTreeMap<String, Vec<String>>>,
);

/// What a render collected, before `AssetManager.getBundledAssets` orders it.
#[derive(Debug, Default)]
pub(crate) struct Collected {
    /// `assets.buckets`: per type ("css", "js"), the buckets in the order
    /// they were first used.
    types: Vec<(String, Vec<String>)>,
    /// `assets[type][file][bucket]`: code in the order it was found.
    code: HashMap<(String, String, String), Vec<String>>,
    pub bucket_graph: DepGraph,
    /// The files (components or the page) that gave code, in the order found.
    sources: Vec<String>,
}

impl Collected {
    /// The files that gave CSS or JS, each once, in the order found.
    pub fn sources(&self) -> &[String] {
        &self.sources
    }

    pub fn add(&mut self, asset_type: &str, file: &str, buckets: &[String], content: String) {
        if !self.sources.iter().any(|s| s == file) {
            self.sources.push(file.to_string());
        }
        let mut last: Option<&String> = None;
        for bucket in buckets {
            if !self.bucket_graph.has_node(bucket) {
                self.bucket_graph.add_node(bucket);
            }
            if let Some(last) = last {
                self.bucket_graph.add_dependency(bucket, last);
            }
            last = Some(bucket);
        }
        let Some(bucket) = buckets.last() else { return };
        let position = match self.types.iter().position(|(t, _)| t == asset_type) {
            Some(i) => i,
            None => {
                self.types.push((asset_type.to_string(), Vec::new()));
                self.types.len() - 1
            }
        };
        let names = &mut self.types[position].1;
        if !names.contains(bucket) {
            names.push(bucket.clone());
        }
        let entries = self
            .code
            .entry((asset_type.to_string(), file.to_string(), bucket.clone()))
            .or_default();
        if !entries.contains(&content) {
            entries.push(content);
        }
    }

    /// `getBundledAssets`. `components` is `orderedComponentListForAssets`.
    pub fn bundle(&self, components: &[String]) -> Bundles {
        // Which bucket first held a piece of code, across both types.
        let mut code_check: HashMap<String, String> = HashMap::new();
        let mut result: Vec<(String, Buckets)> = Vec::new();

        for (asset_type, names) in &self.types {
            let mut buckets: Buckets = names
                .iter()
                .map(|name| (name.clone(), self.ordered(asset_type, name, components)))
                .collect();

            let keys: Vec<String> = buckets.iter().map(|(n, _)| n.clone()).collect();
            for bucket_name in keys {
                let entries = get(&buckets, &bucket_name).cloned().unwrap_or_default();
                for entry in entries {
                    let Some(previous) = code_check.get(&entry).cloned() else {
                        code_check.insert(entry, bucket_name.clone());
                        continue;
                    };
                    let upstream = self.bucket_graph.dependencies_of(&bucket_name).pop();
                    if let Some(set) = get_mut(&mut buckets, &previous) {
                        set.retain(|e| *e != entry);
                    }
                    if let Some(upstream) = upstream {
                        if let Some(set) = get_mut(&mut buckets, &bucket_name) {
                            set.retain(|e| *e != entry);
                        }
                        match get_mut(&mut buckets, &upstream) {
                            Some(set) => {
                                if !set.contains(&entry) {
                                    set.push(entry);
                                }
                            }
                            None => buckets.push((upstream, vec![entry])),
                        }
                    }
                }
            }
            // No empty buckets, except default.
            buckets.retain(|(name, set)| name == "default" || !set.is_empty());
            result.push((asset_type.clone(), buckets));
        }

        let mut css = Vec::new();
        let mut js = Vec::new();
        let mut out = BTreeMap::new();
        for (asset_type, buckets) in result {
            let mut map = BTreeMap::new();
            for (name, set) in buckets {
                if name == "default" && asset_type == "css" {
                    css = set;
                } else if name == "default" && asset_type == "js" {
                    js = set;
                } else {
                    map.insert(name, set);
                }
            }
            out.insert(asset_type, map);
        }
        (css, js, out)
    }

    fn ordered(&self, asset_type: &str, bucket: &str, components: &[String]) -> Vec<String> {
        let mut set: Vec<String> = Vec::new();
        for component in components {
            let key = (
                asset_type.to_string(),
                component.clone(),
                bucket.to_string(),
            );
            for entry in self.code.get(&key).into_iter().flatten() {
                if !set.contains(entry) {
                    set.push(entry.clone());
                }
            }
        }
        set
    }
}

fn get<'a>(buckets: &'a [(String, Vec<String>)], name: &str) -> Option<&'a Vec<String>> {
    buckets.iter().find(|(n, _)| n == name).map(|(_, s)| s)
}

fn get_mut<'a>(
    buckets: &'a mut [(String, Vec<String>)],
    name: &str,
) -> Option<&'a mut Vec<String>> {
    buckets.iter_mut().find(|(n, _)| n == name).map(|(_, s)| s)
}
