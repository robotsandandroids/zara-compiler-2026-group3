pub mod lower;
pub mod tac;

pub use lower::lower;

#[cfg(test)]
mod tests {
    use super::tac::{Instruction, Operand, Place, TacBinOp, TacProgram};
    use super::*;
    use crate::frontend::parser;
    use crate::frontend::sem_analysis::analyzer::Analyzer;

    fn lower_source(source: &str) -> TacProgram {
        let program = parser::parse("test.zara", source).expect("parse should succeed");
        let mut analyzer = Analyzer::new();
        let errors = analyzer.analyze(&program);
        assert!(errors.is_empty(), "semantic errors: {errors:?}");
        lower(&program)
    }

    fn lower_alpha_renamed(source: &str) -> TacProgram {
        let program = parser::parse("test.zara", source).expect("parse should succeed");
        let mut analyzer = Analyzer::new();
        let errors = analyzer.analyze(&program);
        assert!(errors.is_empty(), "semantic errors: {errors:?}");
        let renamed = analyzer.alpha_rename(&program);
        lower(&renamed)
    }

    #[test]
    fn lowers_arithmetic_and_unary_expressions() {
        let tac = lower_source(
            r#"
            fn int calc(int a, int b) {
                int x = -a + b * 2;
                bool flag = !(a == b);
                int pos = +a;
                return x + pos;
            }
            "#,
        );
        assert_eq!(tac.functions.len(), 1);
        let f = &tac.functions[0];
        assert_eq!(f.name, "calc");
        assert_eq!(f.params.len(), 2);
        let printed = tac.to_string();
        assert!(printed.contains("t0 = -a"), "{printed}");
        assert!(printed.contains("t1 = b * 2"), "{printed}");
        assert!(printed.contains("t2 = t0 + t1"), "{printed}");
        assert!(printed.contains("x = t2"), "{printed}");
        assert!(printed.contains("t4 = !t3"), "{printed}");
        assert!(printed.contains("pos = a"), "{printed}");
        assert!(printed.contains("return t5"), "{printed}");
    }

    #[test]
    fn lowers_compound_assign_and_inc_dec() {
        let tac = lower_source(
            r#"
            fn int main() {
                int x = 10;
                x += 5;
                int a = x++;
                int b = ++x;
                return a + b;
            }
            "#,
        );
        let f = &tac.functions[0];
        assert!(matches!(
            &f.instructions[0],
            Instruction::Copy {
                dst: Place::Var(v),
                src: Operand::Int(10)
            } if v == "x"
        ));
        assert!(matches!(
            &f.instructions[1],
            Instruction::Binary {
                op: TacBinOp::Add,
                left: Operand::Var(v),
                right: Operand::Int(5),
                ..
            } if v == "x"
        ));
        let printed = tac.to_string();
        assert!(printed.contains("a = t1"), "{printed}");
        assert!(printed.contains("b = t3"), "{printed}");
    }

    #[test]
    fn lowers_if_else_and_loops_with_break_continue() {
        let tac = lower_source(
            r#"
            fn int main() {
                int sum = 0;
                for (int i = 0; i < 10; i++) {
                    if (i == 3) continue;
                    if (i == 7) break;
                    sum += i;
                }
                while (sum > 0) {
                    sum--;
                }
                do {
                    sum++;
                } while (sum < 2);
                return sum;
            }
            "#,
        );
        let printed = tac.to_string();
        assert!(printed.contains("ifFalse"), "{printed}");
        assert!(printed.contains("if "), "{printed}");
        assert!(printed.contains("goto L"), "{printed}");
        // L0 = cond, L1 = update, L2 = end
        assert!(printed.contains("goto L1"), "{printed}");
        assert!(printed.contains("goto L2"), "{printed}");
    }

    #[test]
    fn lowers_arrays_and_pointers() {
        let tac = lower_source(
            r#"
            fn void main() {
                int[] arr = [1, 2, 3];
                arr[0] = 42;
                int v = arr[1];
                int x = 5;
                int *p = &x;
                *p = v;
            }
            "#,
        );
        let printed = tac.to_string();
        assert!(printed.contains("[1, 2, 3]"), "{printed}");
        assert!(printed.contains("arr[0] = 42"), "{printed}");
        assert!(printed.contains("arr[1]"), "{printed}");
        assert!(printed.contains("&x"), "{printed}");
        assert!(printed.contains("*p = v"), "{printed}");
    }

    #[test]
    fn lowers_classes_methods_new_and_dynamic_cast() {
        let tac = lower_source(
            r#"
            class Dog {
                string name;
            }
            impl Dog {
                fn string get_name() {
                    return self.name;
                }
            }
            fn void main() {
                Dog *d = new Dog("Rex");
                string n = d.get_name();
                Dog *c = dynamic_cast(d);
            }
            "#,
        );
        assert_eq!(tac.classes.len(), 1);
        assert_eq!(tac.classes[0].name, "Dog");
        assert_eq!(tac.functions.len(), 2);
        assert_eq!(tac.functions[0].name, "Dog::get_name");
        assert_eq!(tac.functions[0].params[0].name, "self");

        let printed = tac.to_string();
        assert!(printed.contains("self.name"), "{printed}");
        assert!(printed.contains("new Dog(\"Rex\")"), "{printed}");
        assert!(printed.contains("call d.get_name()"), "{printed}");
        assert!(printed.contains("dynamic_cast(d)"), "{printed}");
    }

    #[test]
    fn lowers_alpha_renamed_shadowed_variables() {
        let tac = lower_alpha_renamed(
            r#"
            fn int main() {
                int x = 1;
                {
                    int x = 2;
                    writeln("{}", x);
                }
                return x;
            }
            "#,
        );
        let f = &tac.functions[0];
        assert_eq!(f.locals.len(), 2);
        assert_ne!(f.locals[0].name, f.locals[1].name);
    }

    #[test]
    fn lowers_valid_example_programs() {
        for path in [
            "examples/functions.zara",
            "examples/scopes.zara",
            "examples/alias.zara",
            "examples/conditionals.zara",
            "examples/loops.zara",
            "examples/arrays.zara",
            "examples/variables.zara",
            "examples/hello_world.zara",
        ] {
            let source = std::fs::read_to_string(path).unwrap();
            let tac = lower_alpha_renamed(&source);
            assert!(
                !tac.functions.is_empty(),
                "expected at least one TAC function for {path}"
            );
        }
    }
}
