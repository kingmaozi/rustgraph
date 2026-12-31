//! Declaration members and non-call expressions, kept separate from call dispatch.
use super::*;

impl WalkCtx<'_> {
    pub(super) fn member(&mut self, n: Node<'_>, owner: &str, exported: bool) {
        let add = |this: &mut Self, id: Node<'_>, name: &str| {
            let sep = if this.lang == L::Rust { "::" } else { "." };
            let q = join_qname(Some(owner), sep, name);
            let vis = if n.kind() == "enum_variant" {
                vis_flag(exported)
            } else {
                this.vis(n, name, exported)
            };
            this.push_sym(
                (name, &q, K::Field, vis),
                (this.txt(n), 320),
                Self::line_bounds(n),
                (0, String::new()),
            );
            this.record_decl(n, None);
            if this.lang == L::Go {
                this.side.member_start(id.start_byte());
            }
        };
        let key = match (self.lang, n.kind()) {
            (L::Rust, "field_declaration" | "enum_variant")
            | (L::Go, "field_declaration")
            | (L::TypeScript | L::Tsx, "property_signature") => "name",
            (
                L::JavaScript | L::TypeScript | L::Tsx,
                "public_field_definition" | "field_definition",
            ) => {
                if n.child_by_field_name("value")
                    .is_some_and(|v| matches!(v.kind(), "arrow_function" | "function_expression"))
                {
                    return;
                }
                if n.child_by_field_name("name").is_some() {
                    "name"
                } else {
                    "property"
                }
            }
            (L::Python, "assignment") if n.child_by_field_name("type").is_some() => "left",
            _ => return,
        };
        for id in n.children_by_field_name(key, &mut n.walk()) {
            if matches!(
                id.kind(),
                "identifier"
                    | "field_identifier"
                    | "property_identifier"
                    | "private_property_identifier"
                    | "string"
            ) {
                add(self, id, self.txt(id).trim_matches(['\'', '"']));
            }
        }
    }

    pub(super) fn members(&mut self, n: Node<'_>, owner: &str, exported: bool) {
        let Some(body) = n.child_by_field_name("body").or_else(|| {
            n.child_by_field_name("value")
                .filter(|v| v.kind() == "object_type")
        }) else {
            return;
        };
        for c in body.named_children(&mut body.walk()) {
            if self.lang == L::Python && c.kind() == "expression_statement" {
                if let Some(a) = c.named_child(0) {
                    self.member(a, owner, exported);
                }
            } else {
                self.member(c, owner, exported);
            }
        }
    }
}
