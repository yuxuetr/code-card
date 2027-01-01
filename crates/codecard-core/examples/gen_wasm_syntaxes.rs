//! Generates the curated, pure-Rust WASM syntax pack (`crates/codecard-core/assets/syntaxes-wasm.packdump`)
//! from `two-face`'s MIT/Apache-2.0 `extra_newlines()` grammar set.
//!
//! Run from workspace root:
//! `cargo run -p codecard-core --example gen_wasm_syntaxes`
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;

use serde_json::json;
use syntect::dumps;
use syntect::parsing::syntax_definition::{
  Context, ContextId, ContextReference, MatchOperation, Pattern, SyntaxDefinition,
};
use syntect::parsing::{ParseState, ScopeStack, SyntaxSet, SyntaxSetBuilder};

/// High-frequency developer languages bundled in minimal WASM builds (`not(feature = "extended-syntaxes")`).
const CORE_SYNTAX_NAMES: &[&str] = &[
  "Plain Text",
  "Rust",
  "TypeScript",
  "TypeScriptReact",
  "JavaScript",
  "Python",
  "Go",
  "C",
  "C++",
  "C#",
  "Java",
  "Kotlin",
  "Swift",
  "SQL",
  "Bourne Again Shell (bash)",
  "YAML",
  "JSON",
  "TOML",
  "HTML",
  "CSS",
  "Diff",
  "Markdown",
  "Dockerfile",
  "Protocol Buffer",
  "GraphQL",
  "XML",
  "Ruby",
  "Makefile",
  "Zig",
  "Lua",
  "Terraform",
  "Regular Expression",
];

fn decode_context_id(cid: ContextId) -> (usize, usize) {
  let val = serde_json::to_value(cid).expect("serialize ContextId");
  let s = val["syntax_index"].as_u64().expect("syntax_index") as usize;
  let c = val["context_index"].as_u64().expect("context_index") as usize;
  (s, c)
}

fn encode_direct_ref(syntax_index: usize, context_index: usize) -> ContextReference {
  serde_json::from_value(json!({
    "Direct": {
      "syntax_index": syntax_index,
      "context_index": context_index,
    }
  }))
  .expect("deserialize ContextReference::Direct")
}

fn collect_direct_refs_in_ctx(ctx: &Context, out: &mut BTreeSet<usize>) {
  if let Some(proto) = ctx.prototype {
    out.insert(decode_context_id(proto).0);
  }
  for pat in &ctx.patterns {
    match pat {
      Pattern::Include(cref) => {
        if let Ok(cid) = cref.id() {
          out.insert(decode_context_id(cid).0);
        }
      }
      Pattern::Match(mp) => {
        if let MatchOperation::Push(refs) | MatchOperation::Set(refs) = &mp.operation {
          for r in refs {
            if let Ok(cid) = r.id() {
              out.insert(decode_context_id(cid).0);
            }
          }
        }
        if let Some(cref) = &mp.with_prototype
          && let Ok(cid) = cref.id()
        {
          out.insert(decode_context_id(cid).0);
        }
      }
    }
  }
}

fn remap_ref(
  cref: &mut ContextReference,
  old_to_new: &BTreeMap<usize, usize>,
  plain_text_main: (usize, usize),
) {
  if let Ok(cid) = cref.id() {
    let (old_s, old_c) = decode_context_id(cid);
    *cref = match old_to_new.get(&old_s) {
      Some(&new_s) => encode_direct_ref(new_s, old_c),
      None => encode_direct_ref(plain_text_main.0, plain_text_main.1),
    };
  }
}

fn remap_definition(
  def: &mut SyntaxDefinition,
  old_to_new: &BTreeMap<usize, usize>,
  plain_text_main: (usize, usize),
) {
  for ctx in def.contexts.values_mut() {
    // Let SyntaxSetBuilder::build() recompute `prototype` cleanly.
    ctx.prototype = None;
    for pat in &mut ctx.patterns {
      match pat {
        Pattern::Include(cref) => remap_ref(cref, old_to_new, plain_text_main),
        Pattern::Match(mp) => {
          if let MatchOperation::Push(refs) | MatchOperation::Set(refs) = &mut mp.operation {
            for r in refs {
              remap_ref(r, old_to_new, plain_text_main);
            }
          }
          if let Some(cref) = &mut mp.with_prototype {
            remap_ref(cref, old_to_new, plain_text_main);
          }
        }
      }
    }
  }
}

fn main() {
  let full: SyntaxSet = two_face::syntax::extra_newlines();
  let full_builder = full.into_builder();
  let all_defs = full_builder.syntaxes();

  let mut kept: BTreeSet<usize> = BTreeSet::new();
  let mut queue: VecDeque<usize> = VecDeque::new();

  for &wanted in CORE_SYNTAX_NAMES {
    let idx = all_defs
      .iter()
      .position(|d| d.name == wanted)
      .unwrap_or_else(|| panic!("core syntax '{wanted}' not found in two-face"));
    if kept.insert(idx) {
      queue.push_back(idx);
    }
  }

  // Pull in all transitive dependencies for non-Markdown syntaxes (e.g. bash helpers, JS regexes).
  // Markdown embeds 100+ languages inside fenced code blocks; unkept languages fall back to Plain Text.
  while let Some(idx) = queue.pop_front() {
    if all_defs[idx].name == "Markdown" {
      continue;
    }
    let mut deps = BTreeSet::new();
    for ctx in all_defs[idx].contexts.values() {
      collect_direct_refs_in_ctx(ctx, &mut deps);
    }
    for dep in deps {
      if kept.insert(dep) {
        queue.push_back(dep);
      }
    }
  }

  let kept_ordered: Vec<usize> = kept.into_iter().collect();
  let old_to_new: BTreeMap<usize, usize> = kept_ordered
    .iter()
    .enumerate()
    .map(|(new_idx, &old_idx)| (old_idx, new_idx))
    .collect();

  let plain_old_idx = all_defs
    .iter()
    .position(|d| d.name == "Plain Text")
    .expect("Plain Text syntax");
  let plain_new_idx = old_to_new[&plain_old_idx];
  let mut plain_keys: Vec<&String> = all_defs[plain_old_idx].contexts.keys().collect();
  plain_keys.sort();
  let plain_main_ctx_idx = plain_keys
    .iter()
    .position(|k| k.as_str() == "main")
    .expect("Plain Text main context");
  let plain_text_main = (plain_new_idx, plain_main_ctx_idx);

  let mut slim_builder = SyntaxSetBuilder::new();
  for &old_idx in &kept_ordered {
    let mut def = all_defs[old_idx].clone();
    remap_definition(&mut def, &old_to_new, plain_text_main);
    slim_builder.add(def);
  }
  let slim = slim_builder.build();

  let unlinked = slim.find_unlinked_contexts();
  assert!(
    unlinked.is_empty(),
    "found unlinked contexts in slim SyntaxSet: {unlinked:?}"
  );

  // Smoke-test highlighting across every target developer language (including TS/TSX/TOML/MD).
  let samples: &[(&str, &str)] = &[
    (
      "rs",
      "pub async fn send(v: u64) -> Result<(), Error> { Ok(()) }\n",
    ),
    (
      "ts",
      "export interface User { id: number; name: string }\nconst u: User = { id: 1, name: 'a' };\n",
    ),
    (
      "tsx",
      "export const Card = ({ title }: { title: string }) => <section className=\"card\">{title}</section>;\n",
    ),
    ("js", "const sum = (a, b) => a + b;\n"),
    (
      "py",
      "def sift_up(heap: list[int], i: int) -> None:\n    return\n",
    ),
    ("go", "func main() { fmt.Println(\"hello\") }\n"),
    ("c", "int main(void) { return 0; }\n"),
    ("cpp", "std::vector<int> v{1, 2, 3};\n"),
    ("cs", "public sealed record User(int Id);\n"),
    (
      "java",
      "public class Main { public static void main(String[] args) {} }\n",
    ),
    ("kt", "fun main() { val x: Int = 42 }\n"),
    ("swift", "struct Point { let x: Int; let y: Int }\n"),
    ("sql", "SELECT id, name FROM users WHERE active = TRUE;\n"),
    ("sh", "for f in *.rs; do echo \"$f\"; done\n"),
    ("yaml", "version: \"0.1\"\nmeta:\n  title: \"Hello\"\n"),
    ("json", "{\"ok\": true, \"count\": 3}\n"),
    (
      "toml",
      "[package]\nname = \"codecard\"\nversion = \"0.9.0\"\n",
    ),
    (
      "html",
      "<div class=\"card\"><style>.a{color:red}</style><script>const x=1;</script></div>\n",
    ),
    ("css", ".card { display: flex; color: #7aa2f7; }\n"),
    (
      "diff",
      "--- a/main.rs\n+++ b/main.rs\n@@ -1 +1 @@\n-let x = 1;\n+let x = 2;\n",
    ),
    (
      "md",
      "# Title\n\n```rust\nfn main() {}\n```\n\n```matlab\nx = 1;\n```\n",
    ),
    (
      "Dockerfile",
      "FROM rust:1.89-slim\nRUN cargo build --release\n",
    ),
    (
      "proto",
      "syntax = \"proto3\";\nmessage Ping { int64 ts = 1; }\n",
    ),
    ("graphql", "type Query { user(id: ID!): User }\n"),
    (
      "xml",
      "<?xml version=\"1.0\"?><svg viewBox=\"0 0 10 10\"/>\n",
    ),
    ("rb", "def greet(name); puts \"hi #{name}\"; end\n"),
    ("Makefile", "build:\n\tcargo build --release\n"),
    ("zig", "pub fn main() void { const x: u32 = 1; }\n"),
    ("lua", "local function add(a, b) return a + b end\n"),
    (
      "tf",
      "resource \"aws_s3_bucket\" \"b\" { bucket = \"demo\" }\n",
    ),
  ];
  for (token, code) in samples {
    let syn = slim
      .find_syntax_by_token(token)
      .unwrap_or_else(|| panic!("token '{token}' missing from slim SyntaxSet"));
    let mut state = ParseState::new(syn);
    let mut stack = ScopeStack::new();
    let mut non_root_ops = 0usize;
    for line in code.split_inclusive('\n') {
      let ops = state
        .parse_line(line, &slim)
        .unwrap_or_else(|e| panic!("parse failed for '{token}': {e}"));
      for (_, op) in ops {
        let _ = stack.apply(&op);
        if stack.len() > 1 {
          non_root_ops += 1;
        }
      }
    }
    assert!(
      non_root_ops > 0,
      "expected syntax scopes for '{token}', got none"
    );
  }

  let compressed = dumps::dump_binary(&slim);
  let roundtrip: SyntaxSet = dumps::from_binary(&compressed);
  assert_eq!(roundtrip.syntaxes().len(), slim.syntaxes().len());

  let out_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    .join("assets")
    .join("syntaxes-wasm.packdump");
  if let Some(parent) = out_path.parent() {
    std::fs::create_dir_all(parent).expect("create assets dir");
  }
  std::fs::write(&out_path, &compressed).expect("write syntaxes-wasm.packdump");

  println!(
    "Generated {} ({} syntaxes, {} bytes / {:.1} KiB):",
    out_path.display(),
    slim.syntaxes().len(),
    compressed.len(),
    compressed.len() as f64 / 1024.0
  );
  for syn in slim.syntaxes() {
    println!("  - {} (exts: {:?})", syn.name, syn.file_extensions);
  }
}
