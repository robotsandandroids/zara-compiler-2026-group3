use std::collections::HashMap;
use std::fmt;
use utils::Location;

use crate::frontend::parser::ast::{
    DeclKind, DeclNode, ExprKind, ExprNode, Program, StmtKind, StmtNode,
};

use super::scope::ScopeArena;
use super::symbol::{Symbol, SymbolId, SymbolInfo};
use super::symbol::Value;

//Semantic error reported by the analyzer
pub struct SemanticError {
    pub message: String,
    pub position: Location,
}

//perform semantic analysis on the zara program
pub struct Analyzer {
    scopes: ScopeArena,
    resolutions: HashMap<Location, SymbolId>,
    next_symbol_id: u32,
    errors: Vec<SemanticError>,
}

impl Analyzer {
    pub fn new() -> Self {
        Self {
            scopes: ScopeArena::new(),
            resolutions: HashMap::new(),
            next_symbol_id: 0,
            errors: Vec::new(),
        }
    }

    //generate a unique ID for every declaration
    fn next_id(&mut self) -> SymbolId {
        let id = SymbolId(self.next_symbol_id);
        self.next_symbol_id += 1;
        id
    }

    /// Creates a symbol and attempts to register it in the current scope.
    fn declare_symbol(
        &mut self,
        name: String,
        kind: Symbol,
        data_type: crate::frontend::parser::ast::Type,
        position: Location,
    ) -> bool {
        let info = SymbolInfo {
            id: self.next_id(),
            kind,
            data_type,
            value: None::<Value>,
            position,
        };

        self.scopes.declare(name.clone(), info)
    }

    //analyze a program
    pub fn analyze(&mut self, program: &Program) -> &[SemanticError] {
        //Register all global functions
        for declaration in program {
            self.register_function(declaration);
        }
        //Analyze function parameters and bodies
        for declaration in program {
            if let DeclKind::Function(function) = &declaration.kind {
                self.analyze_function(function, declaration.pos);
            }
        }

        &self.errors
    }

    //register a function in the global scope
    fn register_function(&mut self, declaration: &DeclNode) {
        let DeclKind::Function(function) = &declaration.kind else {
            return;
        };

        let registered = self.declare_symbol(
            function.name.clone(),
            Symbol::Function,
            function.return_type.clone(),
            declaration.pos,
        );

        if !registered {
            self.errors.push(SemanticError {
                message: format!(
                             "Function '{}' is already declared in this scope.",
                             function.name
                         ),
                         position: declaration.pos,
            });
        }
    }

    //create a function scope and register its params
    fn analyze_function(
        &mut self,
        function: &crate::frontend::parser::ast::FunctionDecl,
        function_position: Location,
    ) {
        self.scopes.enter_scope();

        for parameter in &function.params {
            let registered = self.declare_symbol(
                parameter.name.clone(),
                Symbol::Variable,
                parameter.ty.clone(),
                function_position,
            );

            if !registered {
                self.errors.push(SemanticError {
                    message: format!(
                                 "Duplicate parameter '{}' in function '{}'.",
                                 parameter.name, function.name
                             ),
                             position: function_position,
                });
            }
        }

        if let Some(body) = &function.body {
            self.analyze_stmt(body);
        }

        self.scopes.exit_scope();
    }
    /// Resolves an identifier against the current scope and its parents.
    fn resolve_name(&mut self, name: &str, position: Location) {
        match self.scopes.lookup(name) {
            Some(info) => {
                self.resolutions.insert(position, info.id);
            }
            None => {
                self.errors.push(SemanticError {
                    message: format!("Undefined identifier '{}'.", name),
                    position,
                });
            }
        }
    }

    /// Returns the symbol ID associated with a resolved identifier location.
    pub fn resolved_symbol(&self, position: Location) -> Option<SymbolId> {
        self.resolutions.get(&position).copied()
    }

    /// Returns all semantic errors found so far.
    pub fn errors(&self) -> &[SemanticError] {
        &self.errors
    }


    /// Analyzes statements recursively.
    fn analyze_stmt(&mut self, statement: &StmtNode) {
        match &statement.kind {
            StmtKind::Empty => {}

            StmtKind::Return(expr) => {
                if let Some(expr) = expr {
                    self.analyze_expr(expr);
                }
            }

            StmtKind::VarDecl { ty, name, init } => {
                // Analyze the initializer before introducing the new name.
                if let Some(expr) = init {
                    self.analyze_expr(expr);
                }

                if !self.declare_symbol(
                    name.clone(),
                    Symbol::Variable,
                    ty.clone(),
                    statement.pos,
                ) {
                    self.errors.push(SemanticError {
                        message: format!(
                                     "Variable '{}' is already declared in this scope.",
                                     name
                                 ),
                                 position: statement.pos,
                    });
                }
            }

            StmtKind::VarDecls { ty, decls } => {
                for declaration in decls {
                    if let Some(expr) = &declaration.init {
                        self.analyze_expr(expr);
                    }

                    if !self.declare_symbol(
                        declaration.name.clone(),
                        Symbol::Variable,
                        ty.clone(),
                        statement.pos,
                    ) {
                        self.errors.push(SemanticError {
                            message: format!(
                                         "Variable '{}' is already declared in this scope.",
                                         declaration.name
                                     ),
                                     position: statement.pos,
                        });
                    }
                }
            }

            StmtKind::TypeAlias { .. } => {}

            StmtKind::Expr(expr) => {
                self.analyze_expr(expr);
            }

            StmtKind::Block(statements) => {
                self.scopes.enter_scope();

                for stmt in statements {
                    self.analyze_stmt(stmt);
                }

                self.scopes.exit_scope();
            }

            StmtKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.analyze_expr(condition);
                self.analyze_stmt(then_branch);

                if let Some(branch) = else_branch {
                    self.analyze_stmt(branch);
                }
            }

            StmtKind::While { condition, body } => {
                self.analyze_expr(condition);
                self.analyze_stmt(body);
            }

            StmtKind::DoWhile { body, condition } => {
                self.analyze_stmt(body);
                self.analyze_expr(condition);
            }

            StmtKind::Break | StmtKind::Continue => {}

            StmtKind::For {
                init,
                condition,
                update,
                body,
            } => {
                self.scopes.enter_scope();

                if let Some(init) = init {
                    self.analyze_stmt(init);
                }

                if let Some(condition) = condition {
                    self.analyze_expr(condition);
                }

                if let Some(update) = update {
                    self.analyze_expr(update);
                }

                self.analyze_stmt(body);

                self.scopes.exit_scope();
            }
        }
    }

    /// Traverses expressions and resolves variable references.
    fn analyze_expr(&mut self, expression: &ExprNode) {
        match &expression.kind {
            ExprKind::Variable(name) => {
                self.resolve_name(name, expression.pos);
            }

            ExprKind::Call { callee, args } => {
                self.analyze_expr(callee);

                for arg in args {
                    self.analyze_expr(arg);
                }
            }

            ExprKind::Field { object, .. } => {
                self.analyze_expr(object);
            }

            ExprKind::New { args, .. } => {
                for arg in args {
                    self.analyze_expr(arg);
                }
            }

            ExprKind::DynamicCast(expr)
                | ExprKind::Deref(expr)
                | ExprKind::AddressOf(expr) => {
                    self.analyze_expr(expr);
                }

            ExprKind::Index { array, index } => {
                self.analyze_expr(array);
                self.analyze_expr(index);
            }

            ExprKind::ArrayLit(elements) => {
                for element in elements {
                    self.analyze_expr(element);
                }
            }

            ExprKind::Assign { target, value }
            | ExprKind::CompoundAssign { target, value, .. } => {
                self.analyze_expr(target);
                self.analyze_expr(value);
            }

            ExprKind::PrefixUpdate { expr, .. }
            | ExprKind::PostfixUpdate { expr, .. }
            | ExprKind::Unary { expr, .. } => {
                self.analyze_expr(expr);
            }

            ExprKind::Binary { left, right, .. } => {
                self.analyze_expr(left);
                self.analyze_expr(right);
            }

            ExprKind::IntLit(_)
                | ExprKind::FloatLit(_)
                | ExprKind::StringLit(_)
                | ExprKind::BoolLit(_)
                | ExprKind::SelfRef => {}}
    }

    pub fn print_errors(&self) {
        for error in &self.errors {
            eprintln!("{}", error);
        }
    }
}

impl Default for Analyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for SemanticError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Semantic error at {}:{}: {}",
            self.position.row,
            self.position.col,
            self.message
        )
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    use crate::frontend::parser::ast::{
        DeclKind, ExprKind, FunctionDecl, Node, Param, StmtKind, Type,
    };
    //helper function

    fn location(row: u32, col: u32) -> Location {
        Location { row, col }
    }

    fn function(
        name: &str,
        params: Vec<Param>,
        body: Option<StmtNode>,
    ) -> DeclNode {
        Node::new(
            DeclKind::Function(FunctionDecl {
                name: name.to_string(),
                return_type: Type::Int,
                params,
                body,
            }),
            location(1, 1),
        )
    }

    fn block(statements: Vec<StmtNode>) -> StmtNode {
        Node::new(
            StmtKind::Block(statements),
            location(1, 1),
        )
    }

    fn variable_statement(name: &str, pos: Location) -> StmtNode {
        Node::new(
            StmtKind::Expr(
                Node::new(
                    ExprKind::Variable(name.to_string()),
                    pos,
                ),
            ),
            pos,
        )
    }

    //function registration
    #[test]
    fn registers_function_successfully() {
        let mut analyzer = Analyzer::new();

        let program = vec![
            function("calculate", vec![], None),
        ];

        analyzer.analyze(&program);

        assert!(analyzer.errors().is_empty());
    }

    #[test]
    fn rejects_duplicate_function_declarations() {
        let mut analyzer = Analyzer::new();

        let program = vec![
            function("calculate", vec![], None),
            function("calculate", vec![], None),
        ];

        analyzer.analyze(&program);

        assert!(!analyzer.errors().is_empty());
    }

    //function parameters
    #[test]
    fn accepts_valid_function_parameters() {
        let mut analyzer = Analyzer::new();

        let params = vec![
            Param {
                name: "age".to_string(),
                ty: Type::Int,
            },
            Param {
                name: "salary".to_string(),
                ty: Type::Float,
            },
        ];

        let program = vec![
            function("employee", params, None),
        ];

        analyzer.analyze(&program);

        assert!(analyzer.errors().is_empty());
    }

    #[test]
    fn rejects_duplicate_parameters() {
        let mut analyzer = Analyzer::new();

        let params = vec![
            Param {
                name: "age".to_string(),
                ty: Type::Int,
            },
            Param {
                name: "age".to_string(),
                ty: Type::Float,
            },
        ];

        let program = vec![
            function("employee", params, None),
        ];

        analyzer.analyze(&program);

        assert!(!analyzer.errors().is_empty());
    }

    //identifier resolution 
    #[test]
    fn reports_undefined_variable() {
        let mut analyzer = Analyzer::new();

        let body = block(vec![
            variable_statement(
                "unknown",
                location(2, 5),
            ),
        ]);

        let program = vec![
            function("main", vec![], Some(body)),
        ];

        analyzer.analyze(&program);

        assert!(!analyzer.errors().is_empty());
    }


    #[test]
    fn resolves_function_parameter() {
        let mut analyzer = Analyzer::new();

        let variable_pos = location(2, 10);

        let params = vec![
            Param {
                name: "age".to_string(),
                ty: Type::Int,
            },
        ];

        let body = block(vec![
            variable_statement("age", variable_pos),
        ]);

        let program = vec![
            function("employee", params, Some(body)),
        ];

        analyzer.analyze(&program);

        assert!(analyzer.errors().is_empty());

        assert!(
            analyzer.resolved_symbol(variable_pos).is_some()
        );
    }

    //function call resolution
    #[test]
    fn resolves_function_declared_later() {
        let mut analyzer = Analyzer::new();

        let call_pos = location(2, 5);

        let call = Node::new(
            ExprKind::Call {
                callee: Box::new(
                            Node::new(
                                ExprKind::Variable(
                                    "calculate".to_string(),
                                ),
                                call_pos,
                            ),
                        ),
                        args: vec![],
            },
            call_pos,
        );

        let main_body = block(vec![
            Node::new(
                StmtKind::Expr(call),
                call_pos,
            ),
        ]);

        let program = vec![
            function("main", vec![], Some(main_body)),
            function("calculate", vec![], None),
        ];

        analyzer.analyze(&program);

        assert!(analyzer.errors().is_empty());
    }
}

