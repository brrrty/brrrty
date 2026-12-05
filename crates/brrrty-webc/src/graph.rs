//! The part of the `dependency-graph` npm package (circular mode) that
//! `@11ty/webc` uses to order component assets and promote duplicate code
//! between buckets. Order matters: it is the order the bundles are written in.

use std::collections::{HashMap, HashSet};

#[derive(Debug, Default, Clone)]
pub(crate) struct DepGraph {
    /// Insertion order, as `Object.keys(this.nodes)`.
    nodes: Vec<String>,
    outgoing: HashMap<String, Vec<String>>,
    incoming: HashMap<String, Vec<String>>,
}

impl DepGraph {
    pub fn has_node(&self, node: &str) -> bool {
        self.outgoing.contains_key(node)
    }

    pub fn add_node(&mut self, node: &str) {
        if !self.has_node(node) {
            self.nodes.push(node.to_string());
            self.outgoing.insert(node.to_string(), Vec::new());
            self.incoming.insert(node.to_string(), Vec::new());
        }
    }

    /// `from` depends on `to`. Both nodes must exist.
    pub fn add_dependency(&mut self, from: &str, to: &str) {
        let out = self.outgoing.entry(from.to_string()).or_default();
        if !out.iter().any(|n| n == to) {
            out.push(to.to_string());
        }
        let inc = self.incoming.entry(to.to_string()).or_default();
        if !inc.iter().any(|n| n == from) {
            inc.push(from.to_string());
        }
    }

    /// Dependencies before the things that need them.
    pub fn overall_order(&self) -> Vec<String> {
        let mut result = Vec::new();
        let mut visited = HashSet::new();
        for node in &self.nodes {
            if self.incoming[node].is_empty() {
                self.dfs(node, &mut visited, &mut result);
            }
        }
        // A cycle with no clear starting point.
        for node in &self.nodes {
            if !result.contains(node) {
                self.dfs(node, &mut visited, &mut result);
            }
        }
        result
    }

    /// Everything `node` needs, without `node` itself.
    pub fn dependencies_of(&self, node: &str) -> Vec<String> {
        let mut result = Vec::new();
        self.dfs(node, &mut HashSet::new(), &mut result);
        result.retain(|n| n != node);
        result
    }

    fn dfs(&self, start: &str, visited: &mut HashSet<String>, result: &mut Vec<String>) {
        if visited.contains(start) {
            return;
        }
        let mut in_path: HashSet<String> = HashSet::new();
        // (node, processed)
        let mut todo = vec![(start.to_string(), false)];
        while let Some((node, processed)) = todo.last().cloned() {
            if !processed {
                if visited.contains(&node) || in_path.contains(&node) {
                    todo.pop();
                    continue;
                }
                in_path.insert(node.clone());
                let index = todo.len() - 1;
                if let Some(edges) = self.outgoing.get(&node) {
                    for next in edges.iter().rev() {
                        todo.push((next.clone(), false));
                    }
                }
                todo[index].1 = true;
            } else {
                todo.pop();
                in_path.remove(&node);
                visited.insert(node.clone());
                result.push(node);
            }
        }
    }
}
