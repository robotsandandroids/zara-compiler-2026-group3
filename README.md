# zara

A Rust project implementing a Zara language compiler.

## Setup

### Prerequisites

- [Rust](https://www.rust-lang.org/) (version 2024 edition or newer)
- Git

### Building

```bash
cargo build
```

### Running the compiler

The compiler can process `.zara` files. Example files are available in the `examples/` directory:

```bash
cargo run -- examples/hello_world.zara
```

### Language grammar

The grammar for the syntax used by the examples is available in
[`examples/zara.ebnf`](examples/zara.ebnf).

### Syntax-directed translation

The compiler can translate a parsed program into readable three-address code:

```bash
cargo run -- translate examples/functions.zara
cargo run -- translate --parser lr examples/loops.zara
```

The translation rules are described in
[`docs/syntax_directed_translation.md`](docs/syntax_directed_translation.md).

### Running tests

```bash
cargo test
```

## Contributing

Please see [CONTRIBUTING.md](CONTRIBUTING.md) for contribution guidelines.

## Contributors

| Name | Registration Number | Role |
| --- | --- | --- |
| Collins Chacha | C026-01-2418/2024 | Group Leader |
| Arnold Mutwiri | C026-01-0748/2024 | Contributor |
| Joseph Ndirangu | C026-01-0807/2024 | Contributor |
| Mark Kiriti | C026-01-0738/2024 | Contributor |
| Mujabi David | C026-01-0802/2024 | Contributor |

## License

This project is licensed under the [Unlicense](LICENSE).
