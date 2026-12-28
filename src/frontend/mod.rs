pub mod bottom_up;
pub mod lexer;
pub mod lr_parser;
pub mod parser;
pub mod sem_analysis;
pub mod translation;

#[cfg(test)]
mod tests {
    use super::*;

    /// Render a program without source locations, which the LALR parser does
    /// not track, so trees from both parsers can be compared directly.
    fn without_locations(program: &parser::ast::Program) -> String {
        format!("{program:#?}")
            .lines()
            .filter(|line| {
                let line = line.trim();
                !line.starts_with("row:") && !line.starts_with("col:")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn parsers_share_the_same_ast() {
        let source = r#"
alias Age = int;
fn int add(int a, int b) { return a + b; }
fn void main() {
    Age x = 20;
    if (x > 0) { x = x - 1; } else { x = 0; }
    while (x < 10) x = x + 1;
    do { x = x - 1; } while (x > 0);
    for (int i = 0; i < 3; i = i + 1) { writeln(i); }
    writeln(add(x, 1));
}
"#;
        let rd = parser::parse("test", source).unwrap();
        let lr = lr_parser::parse("test", source).unwrap();

        assert_eq!(without_locations(&rd), without_locations(&lr));
    }

    #[test]
    fn parsers_share_the_same_ast_for_unary_plus_compound_assign_and_inc_dec() {
        let source = r#"
fn void main() {
    int x = +1;
    x += 2;
    x -= 1;
    x *= 3;
    x /= 2;
    x++;
    x--;
    ++x;
    --x;
    for (int i = 0; i < 10; i++) {
        writeln(i);
    }
}
"#;
        let rd = parser::parse("test", source).unwrap();
        let lr = lr_parser::parse("test", source).unwrap();
        let bu = bottom_up::parse_with_trace("test", source).unwrap().ast;

        assert_eq!(without_locations(&rd), without_locations(&lr));
        assert_eq!(rd, bu);
    }

    #[test]
    fn parsers_share_the_same_ast_for_multiple_declarators() {
        let source = r#"
fn void main() {
    int a, b = 2, c;
    for (int i = 0, j = 1; i < 3; i = i + 1) {
        writeln(i + j);
    }
}
"#;
        let rd = parser::parse("test", source).unwrap();
        let lr = lr_parser::parse("test", source).unwrap();
        let bu = bottom_up::parse_with_trace("test", source).unwrap().ast;

        assert_eq!(without_locations(&rd), without_locations(&lr));
        assert_eq!(rd, bu);
    }

    #[test]
    fn parsers_share_the_same_entry_point_shape() {
        // Both parsers accept a source name and text and return a `Program`.
        let source = "fn void main() { return 0; }";
        let rd: parser::ast::Program = parser::parse("test", source).unwrap();
        let lr: parser::ast::Program = lr_parser::parse("test", source).unwrap();

        assert_eq!(rd.len(), lr.len());
    }

    #[test]
    fn parsers_share_the_same_ast_for_deref_and_address_of() {
        let source = r#"
fn void main() {
    int p = &x;
    *d = 1;
    int y = *a * *b;
}
"#;
        let rd = parser::parse("test", source).unwrap();
        let lr = lr_parser::parse("test", source).unwrap();
        let bu = bottom_up::parse_with_trace("test", source).unwrap().ast;

        assert_eq!(without_locations(&rd), without_locations(&lr));
        assert_eq!(rd, bu);
    }

    #[test]
    fn top_level_statements_are_rejected_consistently() {
        // Declaration-only file policy.
        let cases = [
            "int x = 1;",
            "x = 1;",
            "return 1;",
            "if (true) { return 1; }",
        ];

        for source in cases {
            assert!(
                parser::parse("test", source).is_err(),
                "rd should reject top-level statement: {source}"
            );
            assert!(
                lr_parser::parse("test", source).is_err(),
                "lr should reject top-level statement: {source}"
            );
            assert!(
                bottom_up::parse_with_trace("test", source).is_err(),
                "bu should reject top-level statement: {source}"
            );
        }

        // Sanity: declarations still parse.
        let ok = "alias Age = int;\nfn void main() { int x = 1; }";
        parser::parse("test", ok).unwrap();
        lr_parser::parse("test", ok).unwrap();
        bottom_up::parse_with_trace("test", ok).unwrap();
    }

    #[test]
    fn parsers_reject_chained_comparisons_and_share_ast_when_parenthesised() {
        for invalid in [
            "fn void main() { bool x = a < b < c; }",
            "fn void main() { bool x = a == b == c; }",
            "fn void main() { bool x = a < b == c; }",
            "fn void main() { bool x = a == b < c; }",
        ] {
            assert!(
                parser::parse("test", invalid).is_err(),
                "LL should reject `{invalid}`"
            );
            assert!(
                lr_parser::parse("test", invalid).is_err(),
                "LR should reject `{invalid}`"
            );
            assert!(
                bottom_up::parse_with_trace("test", invalid).is_err(),
                "bottom_up should reject `{invalid}`"
            );
        }

        let valid = "fn void main() { bool x = (a < b) < c; bool y = (a == b) == c; }";
        let rd = parser::parse("test", valid).unwrap();
        let lr = lr_parser::parse("test", valid).unwrap();
        let bu = bottom_up::parse_with_trace("test", valid).unwrap().ast;

        assert_eq!(without_locations(&rd), without_locations(&lr));
        assert_eq!(rd, bu);
    }

    #[test]
    fn lr_parser_matches_ll_on_classes_archetypes_impls_arrays_and_locations() {
        let source = r#"
archetype Animal {
    fn void breathe();
    fn void move();
}

class Dog {
    string name;
}

class Puppy extends Dog {}

impl Animal for Dog {
    fn void move() {
        writeln("moving");
    }
    fn void breathe() {
        writeln(self.name);
    }
}

fn void main() {
    int[3] nums = [1, 2, 3];
    int[] empty = [];
    int first = nums[0];
    nums[1] = 42;
    Dog d = new Dog("Samo");
    d.name = "Rex";
    Dog cast_d = dynamic_cast(d);
    ;
}
"#;
        let rd = parser::parse("test", source).unwrap();
        let lr = lr_parser::parse("test", source).unwrap();
        assert_eq!(without_locations(&rd), without_locations(&lr));
        assert!(lr[0].pos.row >= 2);
    }
}
