mod frontend;

use crate::frontend::lexer::Lexer;
use crate::frontend::lr_parser;
use crate::frontend::parser;
use crate::frontend::sem_analysis::analyzer::Analyzer;
use clap::{CommandFactory, Parser, Subcommand, ValueEnum, error::ErrorKind};
use miette::Report;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Parser implementation used by `parse`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum ParserKind {
    /// Hand-written recursive descent parser
    #[value(name = "rd", alias = "recursive-descent")]
    RecursiveDescent,
    /// Generated LALR(1) parser
    #[value(name = "lr", alias = "lalr")]
    Lr,
    /// Hand-written bottom-up shift-reduce parser (shows trace/conflicts)
    #[value(name = "bu", alias = "bottom-up")]
    BottomUp,
}

/// Zara Compiler
#[derive(Parser, Debug)]
#[command(version, about, long_about = None, subcommand_negates_reqs = true)]
struct Args {
    #[command(subcommand)]
    command: Option<Command>,
    /// Files to compile that end with .zara
    #[arg(required_unless_present = "zen")]
    files: Vec<PathBuf>,
    /// Lexically analyze a file
    #[arg(short, long)]
    lex: bool,
    /// Print the zen of zara then exit
    #[arg(short, long)]
    zen: bool,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Parse a file and print its syntax tree
    Parse {
        /// Parser implementation to use
        #[arg(value_enum)]
        parser: ParserKind,
        /// Files to parse that end with .zara
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },

    /// Perform semantic analysis on a file
    Analyze {
        /// Parser implementation to use
        #[arg(short, long, value_enum, default_value = "rd")]
        parser: ParserKind,

        /// Files to analyze
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },

    /// Translate a file to three-address code using syntax-directed translation
    Translate {
        /// Parser implementation to use
        #[arg(short, long, value_enum, default_value = "rd")]
        parser: ParserKind,

        /// Files to translate
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
}

fn read_source(file_path: &Path) -> Result<(String, String), ExitCode> {
    let ext = file_path.extension();
    if ext.is_none() || ext.unwrap() != "zara" {
        eprintln!(
            "ERROR: file {} does not have .zara extension",
            file_path.display()
        );
        return Err(ExitCode::from(2));
    }

    let source = match fs::read_to_string(file_path) {
        Ok(source) => source,
        Err(err) => {
            eprintln!("ERROR: failed to read file {}: {err}", file_path.display());
            return Err(ExitCode::from(2));
        }
    };

    Ok((file_path.display().to_string(), source))
}

fn parse_with(parser: ParserKind, name: &str, source: &str) -> Result<String, String> {
    match parser {
        ParserKind::BottomUp => {
            let out = frontend::bottom_up::parse_with_trace(name, source)
                .map_err(Report::new)
                .map_err(|err| format!("{err:?}"))?;
            let mut text = String::new();
            for (i, step) in out.trace.iter().enumerate() {
                text.push_str(&format!(
                    "{:>3}. {:<50} | lookahead={:<12} | stack={}\n",
                    i + 1,
                    step.action,
                    step.lookahead,
                    step.stack
                ));
            }
            if !out.conflicts.is_empty() {
                text.push_str("=== Conflicts (resolved) ===\n");
                for c in &out.conflicts {
                    text.push_str(&format!("- {c}\n"));
                }
            }
            text.push_str("=== AST ===\n");
            text.push_str(&format!("{:#?}", out.ast));
            Ok(text)
        }
        _ => {
            let program = match parser {
                ParserKind::RecursiveDescent => parser::parse(name, source).map_err(Report::new),
                ParserKind::Lr => lr_parser::parse(name, source).map_err(Report::new),
                ParserKind::BottomUp => unreachable!(),
            }
            .map_err(|err| format!("{err:?}"))?;
            Ok(format!("{program:#?}"))
        }
    }
}

fn main() -> ExitCode {
    let args = match Args::try_parse() {
        Ok(args) => args,
        Err(e) => match e.kind() {
            ErrorKind::MissingRequiredArgument => {
                eprintln!("ERROR: no input files given\n");
                eprintln!("{}", Args::command().render_help());
                std::process::exit(2);
            }
            _ => e.exit(),
        },
    };

    if let Some(Command::Analyze { parser, files }) = args.command {
        for file_path in files {
            let (name, source) = match read_source(&file_path) {
                Ok(source) => source,
                Err(code) => return code,
            };

            // Stage 1: Parse the source into an AST.
            let program = match parser {
                ParserKind::RecursiveDescent => {
                    parser::parse(&name, &source).map_err(|err| format!("{:?}", Report::new(err)))
                }

                ParserKind::Lr => lr_parser::parse(&name, &source)
                    .map_err(|err| format!("{:?}", Report::new(err))),

                ParserKind::BottomUp => {
                    eprintln!("Bottom-up parser is not yet supported for semantic analysis.");
                    return ExitCode::from(1);
                }
            };

            let program = match program {
                Ok(program) => program,
                Err(err) => {
                    eprintln!("{err}");
                    return ExitCode::from(1);
                }
            }; // Stage 2: Perform semantic analysis.
            let mut analyzer = Analyzer::new();
            let errors = analyzer.analyze(&program);
            let has_errors = !errors.is_empty();

            if has_errors {
                analyzer.print_diagnostics(&name, &source);
                return ExitCode::from(1);
            }

            println!("Semantic analysis passed: {}", file_path.display());
        }

        return ExitCode::SUCCESS;
    }

    if let Some(Command::Translate { parser, files }) = args.command {
        for file_path in files {
            let (name, source) = match read_source(&file_path) {
                Ok(source) => source,
                Err(code) => return code,
            };

            let program = match parser {
                ParserKind::RecursiveDescent => {
                    parser::parse(&name, &source).map_err(|err| format!("{:?}", Report::new(err)))
                }
                ParserKind::Lr => lr_parser::parse(&name, &source)
                    .map_err(|err| format!("{:?}", Report::new(err))),
                ParserKind::BottomUp => frontend::bottom_up::parse_with_trace(&name, &source)
                    .map(|output| output.ast)
                    .map_err(|err| format!("{:?}", Report::new(err))),
            };

            let program = match program {
                Ok(program) => program,
                Err(err) => {
                    eprintln!("{err}");
                    return ExitCode::from(1);
                }
            };

            println!("{}", frontend::translation::translate(&program));
        }
        return ExitCode::SUCCESS;
    }

    if let Some(Command::Parse { parser, files }) = args.command {
        for file_path in files {
            let (name, source) = match read_source(&file_path) {
                Ok(source) => source,
                Err(code) => return code,
            };
            match parse_with(parser, &name, &source) {
                Ok(ast) => println!("{ast}"),
                Err(err) => {
                    eprintln!("{err}");
                    return ExitCode::from(1);
                }
            }
        }
        return ExitCode::SUCCESS;
    }

    if args.zen {
        println!("Zen Of Zara");
        println!("- If dogma doesn't guide us, what will?");
        println!("- S2l0dWt1IFN1Y2tz");
        return ExitCode::SUCCESS;
    }
    if args.lex {
        for file_path in args.files {
            let (name, source) = match read_source(&file_path) {
                Ok(source) => source,
                Err(code) => return code,
            };
            println!(
                "===========Lexical Analysis({})==============",
                file_path.display()
            );
            let mut lexer = Lexer::new(&name, &source);
            for token in lexer.by_ref() {
                println!("{:?}", token);
            }
            if let Some(err) = lexer.take_error() {
                eprintln!("{:?}", Report::new(err));
                return ExitCode::from(1);
            }
        }
        return ExitCode::SUCCESS;
    }

    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_args(extra: &[&str]) -> Args {
        let mut argv = vec!["zara", "parse"];
        argv.extend_from_slice(extra);
        Args::try_parse_from(argv).unwrap()
    }

    fn parser_for(parser: &str) -> ParserKind {
        match parse_args(&[parser, "test.zara"]).command {
            Some(Command::Parse { parser, .. }) => parser,
            _ => panic!("expected a parse subcommand"),
        }
    }

    #[test]
    fn parse_subcommand_requires_a_parser() {
        assert!(Args::try_parse_from(["zara", "parse", "test.zara"]).is_err());
    }

    #[test]
    fn selects_recursive_descent_parser() {
        assert_eq!(parser_for("rd"), ParserKind::RecursiveDescent);
        assert_eq!(
            parser_for("recursive-descent"),
            ParserKind::RecursiveDescent
        );
    }

    #[test]
    fn selects_lr_parser() {
        assert_eq!(parser_for("lr"), ParserKind::Lr);
        assert_eq!(parser_for("lalr"), ParserKind::Lr);
    }

    #[test]
    fn rejects_unknown_parser() {
        assert!(Args::try_parse_from(["zara", "parse", "yacc", "test.zara"]).is_err());
    }

    #[test]
    fn parse_subcommand_requires_files() {
        assert!(Args::try_parse_from(["zara", "parse", "rd"]).is_err());
    }

    #[test]
    fn top_level_files_are_still_required() {
        assert!(Args::try_parse_from(["zara"]).is_err());
        assert!(Args::try_parse_from(["zara", "--lex"]).is_err());
    }

    #[test]
    fn both_parsers_parse_valid_source() {
        let source = "fn void main() { int x = 1 + 2 * 3; }";
        let rd = parse_with(ParserKind::RecursiveDescent, "test", source).unwrap();
        let lr = parse_with(ParserKind::Lr, "test", source).unwrap();
        assert!(rd.contains("Binary"));
        assert!(lr.contains("Binary"));
    }

    #[test]
    fn analyze_cli_accepts_valid_examples_and_rejects_invalid_example() {
        for path in [
            "examples/functions.zara",
            "examples/scopes.zara",
            "examples/alias.zara",
            "examples/conditionals.zara",
            "examples/loops.zara",
            "examples/arrays.zara",
        ] {
            let source = fs::read_to_string(path).unwrap();
            let program = parser::parse(path, &source).unwrap();
            let mut analyzer = Analyzer::new();
            let errors = analyzer.analyze(&program);
            assert!(
                errors.is_empty(),
                "expected {path} to pass semantic analysis, got: {:?}",
                errors
            );
        }

        let bad_source = fs::read_to_string("examples/analyze.zara").unwrap();
        let bad_program = parser::parse("examples/analyze.zara", &bad_source).unwrap();
        let mut analyzer = Analyzer::new();
        let errors = analyzer.analyze(&bad_program);
        assert!(!errors.is_empty());
        let rendered = format!(
            "{:?}",
            errors[0].to_report("examples/analyze.zara", &bad_source)
        );
        assert!(rendered.contains("Undefined identifier 'age'"));
    }
}
