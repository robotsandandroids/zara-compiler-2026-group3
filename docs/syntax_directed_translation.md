# Syntax-Directed Translation

The compiler translates a parsed Zara program into readable three-address code
using syntax-directed translation rules. Each AST node has one rule that
produces an operand, appends instructions, or emits a function.

## Usage

```bash
cargo run -- translate examples/functions.zara
cargo run -- translate --parser lr examples/loops.zara
cargo run -- translate --parser bu examples/classes.zara
```

The `translate` subcommand accepts the same parser choices as `parse` and
`analyze`: `rd` (recursive descent, default), `lr` (LALR), and `bu`
(bottom-up).

## Translation rules

Expressions return an `Operand` (`t0`, a variable name, or a literal).
Statements append instructions to the current function. New temporaries are
named `t0`, `t1`, ... and labels are named after their purpose (`while_0`,
`else_1`, ...).

| Zara construct | Translation |
| --- | --- |
| `a + b`, comparisons | `t0 = a + b` |
| unary `-x`, `!x` | `t0 = -x` |
| variable assignment | `x = value` |
| field assignment | `obj.field = value` |
| array assignment | `arr[index] = value` |
| pointer assignment | `*pointer = value` |
| compound assignment `x += 1` | load, binary op, store |
| update `x++` / `++x` | load, add/subtract 1, store |
| `if (cond) then else other` | `ifFalse` jump to `else`, `goto` `endif` |
| `while (cond) body` | condition check, `ifFalse` to `endwhile`, `goto` start |
| `do body while (cond)` | body, condition check, `goto` body |
| `for (init; cond; update) body` | init, condition check, body, update label, `goto` start |
| `break` / `continue` | jump to current loop's exit / next iteration label |
| `return;` / `return expr;` | `return` / `return value` |
| `f(a, b)` | `t0 = f(a, b)` |
| `obj.method(a)` | `t0 = obj.method(a)` |
| `new Class(args)` | `t0 = new Class(args)` |
| arrays, fields, indexing | `t0 = [...]`, `t0 = obj.field`, `t0 = arr[index]` |
| `dynamic_cast`, deref, address-of | dedicated unary instructions |
| functions and impl/archetype methods | one translated function each |

## Example

For `examples/functions.zara`:

```rust
fn int calculate(int x, int y) {
    return x + y;
}

fn int main() {
    return calculate(10, 20);
}
```

The translated output is:

```text
fn int calculate(int x, int y) {
    t0 = x + y
    return t0
}

fn int main() {
    t0 = calculate(10, 20)
    return t0
}
```
