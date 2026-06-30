#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/.."

JSON=${RUSTDOC_JSON:-target/doc/jj_lib.json}

if ! command -v jq >/dev/null; then
  echo "error: jq is required" >&2
  exit 1
fi

if ! rustup toolchain list | grep -q '^nightly'; then
  echo "error: rustdoc JSON requires a nightly Rust toolchain" >&2
  exit 1
fi

if [[ ! -f "$JSON" ]] || [[ "$(jq -r '.includes_private' "$JSON")" != "true" ]]; then
  cargo +nightly rustdoc -p jj-lib --lib -- \
    -Z unstable-options \
    --output-format json \
    --document-private-items
fi

read -r -d '' JQ_COMMON <<'JQ' || true
def typefmt:
  if has("resolved_path") then
    .resolved_path as $p |
    ($p.path
      + (if ($p.args? | type) == "object" and ($p.args.angle_bracketed? | type) == "object" then
          "<" + ($p.args.angle_bracketed.args
            | map(if has("type") then (.type | typefmt)
                  elif has("lifetime") then .lifetime
                  else "?" end)
            | join(", ")) + ">"
        else "" end))
  elif has("primitive") then .primitive
  elif has("generic") then .generic
  elif has("borrowed_ref") then
    "&" + (if .borrowed_ref.lifetime then .borrowed_ref.lifetime + " " else "" end)
    + (.borrowed_ref.type | typefmt)
  elif has("tuple") then "(" + (.tuple | map(typefmt) | join(", ")) + ")"
  elif has("slice") then "[" + (.slice | typefmt) + "]"
  elif has("array") then "[" + (.array.type | typefmt) + "; " + (.array.len | tostring) + "]"
  elif has("dyn_trait") then "dyn " + (.dyn_trait.traits | map(.trait.path) | join(" + "))
  else (keys | join("|")) end;

def path_to_id($path):
  .paths
  | to_entries[]
  | select(.value.path == $path)
  | .key;

def item($doc; $id):
  $doc.index[($id | tostring)];

def field_shape($doc; $id):
  item($doc; $id) as $field |
  {
    name: $field.name,
    type: ($field.inner.struct_field | typefmt),
    visibility: $field.visibility,
    line: $field.span.begin[0]
  };

def struct_shape($doc; $id):
  item($doc; $id) as $item |
  {
    id: ($id | tonumber),
    path: ($doc.paths[($id | tostring)].path | join("::")),
    kind: "struct",
    line: $item.span.begin[0],
    fields: ($item.inner.struct.kind.plain.fields | map(field_shape($doc; .)))
  };

def variant_shape($doc; $id):
  item($doc; $id) as $variant |
  {
    name: $variant.name,
    line: $variant.span.begin[0]
  } + (
    if $variant.inner.variant.kind.struct? then
      {
        kind: "struct",
        fields: ($variant.inner.variant.kind.struct.fields | map(field_shape($doc; .)))
      }
    elif $variant.inner.variant.kind.tuple? then
      {
        kind: "tuple",
        fields: ($variant.inner.variant.kind.tuple | map(field_shape($doc; .)))
      }
    else
      { kind: "plain", fields: [] }
    end
  );

def enum_shape($doc; $id):
  item($doc; $id) as $item |
  {
    id: ($id | tonumber),
    path: ($doc.paths[($id | tostring)].path | join("::")),
    kind: "enum",
    line: $item.span.begin[0],
    variants: ($item.inner.enum.variants | map(variant_shape($doc; .)))
  };
JQ

section() {
  printf '\n## %s\n\n' "$1"
}

section "Path lookup"
jq "$JQ_COMMON
  [
    [\"jj_lib\", \"backend\", \"Commit\"],
    [\"jj_lib\", \"backend\", \"TreeValue\"],
    [\"jj_lib\", \"backend\", \"Tree\"],
    [\"jj_lib\", \"op_store\", \"Operation\"],
    [\"jj_lib\", \"op_store\", \"View\"],
    [\"jj_lib\", \"commit\", \"Commit\"],
    [\"jj_lib\", \"tree\", \"Tree\"],
    [\"jj_lib\", \"merged_tree\", \"MergedTree\"]
  ] as \$paths
  | [
      \$paths[] as \$path
      | path_to_id(\$path) as \$id
      | {
          id: (\$id | tonumber),
          path: (\$path | join(\"::\")),
          kind: .paths[\$id].kind
        }
    ]" "$JSON"

section "Backend commit shape"
jq "$JQ_COMMON
  . as \$doc
  | struct_shape(\$doc; path_to_id([\"jj_lib\", \"backend\", \"Commit\"]))" "$JSON"

section "Tree value enum shape"
jq "$JQ_COMMON
  . as \$doc
  | enum_shape(\$doc; path_to_id([\"jj_lib\", \"backend\", \"TreeValue\"]))" "$JSON"

section "Backend tree private storage shape"
jq "$JQ_COMMON
  . as \$doc
  | struct_shape(\$doc; path_to_id([\"jj_lib\", \"backend\", \"Tree\"]))" "$JSON"

section "Operation graph shape"
jq "$JQ_COMMON
  . as \$doc
  | {
      operation: struct_shape(\$doc; path_to_id([\"jj_lib\", \"op_store\", \"Operation\"])),
      view: struct_shape(\$doc; path_to_id([\"jj_lib\", \"op_store\", \"View\"]))
    }" "$JSON"

section "Runtime wrapper shapes"
jq "$JQ_COMMON
  . as \$doc
  | [
      struct_shape(\$doc; path_to_id([\"jj_lib\", \"commit\", \"Commit\"])),
      struct_shape(\$doc; path_to_id([\"jj_lib\", \"tree\", \"Tree\"])),
      struct_shape(\$doc; path_to_id([\"jj_lib\", \"merged_tree\", \"MergedTree\"]))
    ]" "$JSON"

section "Simple object graph edges"
jq "$JQ_COMMON
  . as \$doc
  | (
    [
      struct_shape(\$doc; path_to_id([\"jj_lib\", \"backend\", \"Commit\"]))
        | .fields[]
        | select(.type | test(\"CommitId|TreeId|ChangeId|Signature|SecureSig\")) as \$field
        | {from: \"backend::Commit\", field: \$field.name, to: \$field.type}
    ]
    +
    [
      enum_shape(\$doc; path_to_id([\"jj_lib\", \"backend\", \"TreeValue\"]))
        | .variants[]
        | . as \$variant
        | \$variant.fields[]
        | {from: (\"backend::TreeValue::\" + \$variant.name), field: .name, to: .type}
    ]
    +
    [
      struct_shape(\$doc; path_to_id([\"jj_lib\", \"backend\", \"Tree\"]))
        | .fields[]
        | {from: \"backend::Tree\", field: .name, to: .type}
    ]
  )" "$JSON"
