use std::collections::{HashMap, HashSet};
use std::fmt;
use utils::Location;

use crate::frontend::parser::ast::{
    ArchetypeDecl, ClassDecl, DeclKind, DeclNode, ExprKind, ExprNode, FunctionDecl, ImplDecl,
    Program, StmtKind, StmtNode, Type,
};

use super::scope::ScopeArena;
use super::symbol::{Symbol, SymbolId, SymbolInfo, Value};

/// Semantic error reported by the analyzer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticError {
    pub message: String,
    pub position: Location,
}

#[derive(Debug, Clone)]
struct ClassInfo {
    extends: Option<String>,
    fields: HashMap<String, Type>,
    methods: HashMap<String, FunctionSig>,
}

#[derive(Debug, Clone)]
struct ArchetypeInfo {
    methods: HashMap<String, FunctionSig>,
}

#[derive(Debug, Clone)]
struct FunctionSig {
    params: Vec<Type>,
    return_type: Type,
}

/// Performs semantic analysis on a Zara program.
pub struct Analyzer {
    scopes: ScopeArena,
    resolutions: HashMap<Location, SymbolId>,
    next_symbol_id: u32,
    errors: Vec<SemanticError>,
    classes: HashMap<String, ClassInfo>,
    archetypes: HashMap<String, ArchetypeInfo>,
    type_aliases: Vec<HashMap<String, Type>>,
    builtins: HashSet<String>,
    loop_depth: usize,
    current_impl_target: Option<String>,
}

impl Analyzer {
    pub fn new() -> Self {
        let mut analyzer = Self {
            scopes: ScopeArena::new(),
            resolutions: HashMap::new(),
            next_symbol_id: 0,
            errors: Vec::new(),
            classes: HashMap::new(),
            archetypes: HashMap::new(),
            type_aliases: vec![HashMap::new()],
            builtins: HashSet::new(),
            loop_depth: 0,
            current_impl_target: None,
        };
        analyzer.register_builtins();
        analyzer
    }

    fn enter_scope(&mut self) {
        self.scopes.enter_scope();
        self.type_aliases.push(HashMap::new());
    }

    fn exit_scope(&mut self) {
        if self.scopes.exit_scope() && self.type_aliases.len() > 1 {
            self.type_aliases.pop();
        }
    }

    fn lookup_type_alias(&self, name: &str) -> Option<&Type> {
        self.type_aliases
            .iter()
            .rev()
            .find_map(|frame| frame.get(name))
    }

    fn insert_type_alias(&mut self, name: String, ty: Type) {
        if let Some(frame) = self.type_aliases.last_mut() {
            frame.insert(name, ty);
        }
    }

    fn resolve_type(&self, ty: &Type) -> Type {
        let mut visited = HashSet::new();
        self.resolve_type_inner(ty, &mut visited)
    }

    fn resolve_type_inner(&self, ty: &Type, visited: &mut HashSet<String>) -> Type {
        match ty {
            Type::Named(name) => {
                if visited.insert(name.clone())
                    && let Some(target) = self.lookup_type_alias(name)
                {
                    let resolved = self.resolve_type_inner(target, visited);
                    visited.remove(name);
                    return resolved;
                }
                Type::Named(name.clone())
            }
            Type::Pointer(inner) => {
                Type::Pointer(Box::new(self.resolve_type_inner(inner, visited)))
            }
            Type::Array(inner, size) => {
                Type::Array(Box::new(self.resolve_type_inner(inner, visited)), *size)
            }
            _ => ty.clone(),
        }
    }

    fn resolve_class_name(&self, name: &str) -> String {
        match self.resolve_type(&Type::Named(name.to_string())) {
            Type::Named(resolved) => resolved,
            _ => name.to_string(),
        }
    }

    fn register_builtins(&mut self) {
        for name in ["writeln", "write"] {
            self.builtins.insert(name.to_string());
            self.declare_symbol(
                name.to_string(),
                Symbol::Function,
                Type::Void,
                Location { row: 0, col: 0 },
            );
        }
    }

    /// Generates a unique ID for every declaration.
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
        data_type: Type,
        position: Location,
    ) -> bool {
        let info = SymbolInfo {
            id: self.next_id(),
            kind,
            data_type,
            value: None::<Value>,
            position,
        };

        self.scopes.declare(name, info)
    }

    fn push_error(&mut self, message: impl Into<String>, position: Location) {
        self.errors.push(SemanticError {
            message: message.into(),
            position,
        });
    }

    /// Analyzes a program.
    pub fn analyze(&mut self, program: &Program) -> &[SemanticError] {
        // Pass 1: Register all top-level declarations in the global scope.
        let mut valid_decls = Vec::with_capacity(program.len());
        for (idx, declaration) in program.iter().enumerate() {
            if self.register_top_level(declaration) {
                valid_decls.push(idx);
            }
        }

        // Pass 2a: Validate type aliases.
        for &idx in &valid_decls {
            let declaration = &program[idx];
            if let DeclKind::TypeAlias { name, ty } = &declaration.kind {
                self.validate_type_alias(name, ty, declaration.pos);
            }
        }

        // Pass 2b: Validate classes (resolve extends through aliases, check cycles & fields).
        for &idx in &valid_decls {
            let declaration = &program[idx];
            if let DeclKind::Class(class) = &declaration.kind {
                self.validate_class(class, declaration.pos);
            }
        }

        // Pass 2c: Validate archetype signatures.
        for &idx in &valid_decls {
            let declaration = &program[idx];
            if let DeclKind::Archetype(archetype) = &declaration.kind {
                self.validate_archetype(archetype, declaration.pos);
            }
        }

        // Pass 2d: Validate impl blocks and register their method signatures.
        for &idx in &valid_decls {
            let declaration = &program[idx];
            if let DeclKind::Impl(impl_decl) = &declaration.kind {
                self.validate_impl(impl_decl, declaration.pos);
            }
        }

        // Pass 3: Analyze function, impl method, and archetype method bodies.
        for &idx in &valid_decls {
            let declaration = &program[idx];
            match &declaration.kind {
                DeclKind::Function(function) => {
                    self.analyze_function(function, declaration.pos);
                }
                DeclKind::Impl(impl_decl) => {
                    let prev_impl = self.current_impl_target.replace(impl_decl.target.clone());
                    for method_node in &impl_decl.methods {
                        self.analyze_function(&method_node.kind, method_node.pos);
                    }
                    self.current_impl_target = prev_impl;
                }
                DeclKind::Archetype(archetype) => {
                    for method_node in &archetype.methods {
                        if method_node.kind.body.is_some() {
                            self.analyze_function(&method_node.kind, method_node.pos);
                        }
                    }
                }
                DeclKind::Class(_) | DeclKind::TypeAlias { .. } => {}
            }
        }

        &self.errors
    }

    fn register_top_level(&mut self, declaration: &DeclNode) -> bool {
        match &declaration.kind {
            DeclKind::Function(function) => {
                if !self.declare_symbol(
                    function.name.clone(),
                    Symbol::Function,
                    function.return_type.clone(),
                    declaration.pos,
                ) {
                    self.push_error(
                        format!(
                            "Function '{}' is already declared in this scope.",
                            function.name
                        ),
                        declaration.pos,
                    );
                    return false;
                }
                true
            }
            DeclKind::Class(class) => {
                if !self.declare_symbol(
                    class.name.clone(),
                    Symbol::Class,
                    Type::Named(class.name.clone()),
                    declaration.pos,
                ) {
                    self.push_error(
                        format!("Class '{}' is already declared in this scope.", class.name),
                        declaration.pos,
                    );
                    return false;
                }
                self.classes.insert(
                    class.name.clone(),
                    ClassInfo {
                        extends: class.extends.clone(),
                        fields: HashMap::new(),
                        methods: HashMap::new(),
                    },
                );
                true
            }
            DeclKind::Archetype(archetype) => {
                if !self.declare_symbol(
                    archetype.name.clone(),
                    Symbol::Archetype,
                    Type::Named(archetype.name.clone()),
                    declaration.pos,
                ) {
                    self.push_error(
                        format!(
                            "Archetype '{}' is already declared in this scope.",
                            archetype.name
                        ),
                        declaration.pos,
                    );
                    return false;
                }
                self.archetypes.insert(
                    archetype.name.clone(),
                    ArchetypeInfo {
                        methods: HashMap::new(),
                    },
                );
                true
            }
            DeclKind::TypeAlias { name, ty } => {
                if !self.declare_symbol(
                    name.clone(),
                    Symbol::TypeAlias,
                    ty.clone(),
                    declaration.pos,
                ) {
                    self.push_error(
                        format!("Type alias '{}' is already declared in this scope.", name),
                        declaration.pos,
                    );
                    return false;
                }
                self.insert_type_alias(name.clone(), ty.clone());
                true
            }
            DeclKind::Impl(impl_decl) => {
                let impl_key = match &impl_decl.archetype {
                    Some(arch) => format!("impl {} for {}", arch, impl_decl.target),
                    None => format!("impl {}", impl_decl.target),
                };
                if !self.declare_symbol(
                    impl_key.clone(),
                    Symbol::Impl,
                    Type::Named(impl_decl.target.clone()),
                    declaration.pos,
                ) {
                    self.push_error(format!("Duplicate '{}' block.", impl_key), declaration.pos);
                    return false;
                }
                true
            }
        }
    }

    fn validate_type_alias(&mut self, name: &str, ty: &Type, position: Location) {
        let mut visited = HashSet::new();
        visited.insert(name.to_string());
        if self.has_type_alias_cycle(ty, &mut visited) {
            self.push_error(
                format!("Cyclic type alias detected for '{}'.", name),
                position,
            );
            return;
        }
        self.validate_type(ty, position);
    }

    fn has_type_alias_cycle(&self, ty: &Type, visited: &mut HashSet<String>) -> bool {
        match ty {
            Type::Named(name) => {
                if !visited.insert(name.clone()) {
                    return true;
                }
                if let Some(target) = self.lookup_type_alias(name) {
                    let cyclic = self.has_type_alias_cycle(target, visited);
                    visited.remove(name);
                    return cyclic;
                }
                visited.remove(name);
                false
            }
            Type::Pointer(inner) | Type::Array(inner, _) => {
                self.has_type_alias_cycle(inner, visited)
            }
            Type::Void | Type::Int | Type::Float | Type::String | Type::Bool => false,
        }
    }

    fn validate_type(&mut self, ty: &Type, position: Location) {
        match ty {
            Type::Void | Type::Int | Type::Float | Type::String | Type::Bool => {}
            Type::Pointer(inner) | Type::Array(inner, _) => {
                self.validate_type(inner, position);
            }
            Type::Named(name) => {
                let is_known = self.classes.contains_key(name)
                    || self.archetypes.contains_key(name)
                    || self.lookup_type_alias(name).is_some();
                if !is_known {
                    self.push_error(format!("Undefined type '{}'.", name), position);
                }
            }
        }
    }

    fn validate_class(&mut self, class: &ClassDecl, position: Location) {
        let resolved_extends = class.extends.as_ref().map(|p| self.resolve_class_name(p));
        if let Some(info) = self.classes.get_mut(&class.name) {
            info.extends = resolved_extends.clone();
        }

        if let Some(parent_name) = &resolved_extends {
            if parent_name == &class.name {
                self.push_error(
                    format!("Class '{}' cannot extend itself.", class.name),
                    position,
                );
            } else if !self.classes.contains_key(parent_name) {
                self.push_error(
                    format!(
                        "Class '{}' extends undefined class '{}'.",
                        class.name, parent_name
                    ),
                    position,
                );
            } else if self.has_inheritance_cycle(&class.name) {
                self.push_error(
                    format!(
                        "Cyclic inheritance detected involving class '{}'.",
                        class.name
                    ),
                    position,
                );
            }
        }

        let mut fields = HashMap::new();
        for field in &class.fields {
            self.validate_type(&field.ty, position);
            if fields
                .insert(field.name.clone(), field.ty.clone())
                .is_some()
            {
                self.push_error(
                    format!(
                        "Duplicate field '{}' in class '{}'.",
                        field.name, class.name
                    ),
                    position,
                );
            }
        }

        if let Some(info) = self.classes.get_mut(&class.name) {
            info.fields = fields;
        }
    }

    fn has_inheritance_cycle(&self, start: &str) -> bool {
        let mut seen = HashSet::new();
        let mut current = Some(start.to_string());
        while let Some(name) = current {
            if !seen.insert(name.clone()) {
                return true;
            }
            current = self.classes.get(&name).and_then(|c| c.extends.clone());
        }
        false
    }

    fn validate_archetype(&mut self, archetype: &ArchetypeDecl, position: Location) {
        let mut methods = HashMap::new();
        for method_node in &archetype.methods {
            let method = &method_node.kind;
            self.validate_type(&method.return_type, method_node.pos);
            let mut param_names = HashSet::new();
            let mut param_types = Vec::with_capacity(method.params.len());
            for param in &method.params {
                self.validate_type(&param.ty, method_node.pos);
                if !param_names.insert(param.name.clone()) {
                    self.push_error(
                        format!(
                            "Duplicate parameter '{}' in archetype method '{}.{}'.",
                            param.name, archetype.name, method.name
                        ),
                        method_node.pos,
                    );
                }
                param_types.push(param.ty.clone());
            }

            if methods
                .insert(
                    method.name.clone(),
                    FunctionSig {
                        params: param_types,
                        return_type: method.return_type.clone(),
                    },
                )
                .is_some()
            {
                self.push_error(
                    format!(
                        "Duplicate method '{}' in archetype '{}'.",
                        method.name, archetype.name
                    ),
                    method_node.pos,
                );
            }
        }

        if let Some(info) = self.archetypes.get_mut(&archetype.name) {
            info.methods = methods;
        } else {
            let _ = position;
        }
    }

    fn validate_impl(&mut self, impl_decl: &ImplDecl, position: Location) {
        let target_name = self.resolve_class_name(&impl_decl.target);
        if !self.classes.contains_key(&target_name) {
            self.push_error(
                format!(
                    "Impl target '{}' is not a declared class.",
                    impl_decl.target
                ),
                position,
            );
        }

        let arch_name_opt = impl_decl
            .archetype
            .as_ref()
            .map(|a| self.resolve_class_name(a));
        if let Some(arch_name) = &arch_name_opt
            && !self.archetypes.contains_key(arch_name)
        {
            self.push_error(
                format!("Undefined archetype '{}' in impl block.", arch_name),
                position,
            );
        }

        let prev_impl = self.current_impl_target.replace(impl_decl.target.clone());
        let mut impl_methods = HashMap::new();
        for method_node in &impl_decl.methods {
            let method = &method_node.kind;
            let sig = FunctionSig {
                params: method.params.iter().map(|p| p.ty.clone()).collect(),
                return_type: method.return_type.clone(),
            };

            if impl_methods
                .insert(method.name.clone(), sig.clone())
                .is_some()
            {
                self.push_error(
                    format!(
                        "Duplicate method '{}' in impl for '{}'.",
                        method.name, impl_decl.target
                    ),
                    method_node.pos,
                );
            }

            if let Some(class_info) = self.classes.get_mut(&target_name) {
                class_info.methods.insert(method.name.clone(), sig);
            }
        }
        self.current_impl_target = prev_impl;

        if let Some(arch_name) = &arch_name_opt
            && let Some(arch_info) = self.archetypes.get(arch_name).cloned()
        {
            for (req_name, req_sig) in &arch_info.methods {
                match impl_methods.get(req_name) {
                    None => {
                        self.push_error(
                            format!(
                                "Class '{}' is missing method '{}' required by archetype '{}'.",
                                impl_decl.target, req_name, arch_name
                            ),
                            position,
                        );
                    }
                    Some(found_sig) if found_sig.params.len() != req_sig.params.len() => {
                        self.push_error(
                            format!(
                                "Method '{}' in impl of '{}' for '{}' has {} parameters, expected {}.",
                                req_name,
                                arch_name,
                                impl_decl.target,
                                found_sig.params.len(),
                                req_sig.params.len()
                            ),
                            position,
                        );
                    }
                    Some(found_sig) => {
                        for (idx, (found_param, req_param)) in found_sig
                            .params
                            .iter()
                            .zip(req_sig.params.iter())
                            .enumerate()
                        {
                            if self.resolve_type(found_param) != self.resolve_type(req_param) {
                                self.push_error(
                                    format!(
                                        "Parameter {} of method '{}' in impl of '{}' for '{}' has type {:?}, expected {:?}.",
                                        idx + 1,
                                        req_name,
                                        arch_name,
                                        impl_decl.target,
                                        found_param,
                                        req_param
                                    ),
                                    position,
                                );
                            }
                        }
                        if self.resolve_type(&found_sig.return_type)
                            != self.resolve_type(&req_sig.return_type)
                        {
                            self.push_error(
                                format!(
                                    "Method '{}' in impl of '{}' for '{}' has return type {:?}, expected {:?}.",
                                    req_name,
                                    arch_name,
                                    impl_decl.target,
                                    found_sig.return_type,
                                    req_sig.return_type
                                ),
                                position,
                            );
                        }
                    }
                }
            }
        }
    }

    /// Creates a function scope and registers its parameters.
    fn analyze_function(&mut self, function: &FunctionDecl, function_position: Location) {
        self.validate_type(&function.return_type, function_position);
        self.enter_scope();

        for parameter in &function.params {
            self.validate_type(&parameter.ty, function_position);
            let registered = self.declare_symbol(
                parameter.name.clone(),
                Symbol::Variable,
                parameter.ty.clone(),
                function_position,
            );

            if !registered {
                self.push_error(
                    format!(
                        "Duplicate parameter '{}' in function '{}'.",
                        parameter.name, function.name
                    ),
                    function_position,
                );
            }
        }

        if let Some(body) = &function.body {
            self.analyze_stmt(body);
        }

        self.exit_scope();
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
                self.validate_type(ty, statement.pos);
                // Analyze the initializer before introducing the new name.
                if let Some(expr) = init {
                    self.analyze_expr(expr);
                }

                if !self.declare_symbol(name.clone(), Symbol::Variable, ty.clone(), statement.pos) {
                    self.push_error(
                        format!("Variable '{}' is already declared in this scope.", name),
                        statement.pos,
                    );
                }
            }

            StmtKind::VarDecls { ty, decls } => {
                self.validate_type(ty, statement.pos);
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
                        self.push_error(
                            format!(
                                "Variable '{}' is already declared in this scope.",
                                declaration.name
                            ),
                            statement.pos,
                        );
                    }
                }
            }

            StmtKind::TypeAlias { name, ty } => {
                if !self.declare_symbol(name.clone(), Symbol::TypeAlias, ty.clone(), statement.pos)
                {
                    self.push_error(
                        format!("Type alias '{}' is already declared in this scope.", name),
                        statement.pos,
                    );
                } else {
                    self.insert_type_alias(name.clone(), ty.clone());
                    self.validate_type_alias(name, ty, statement.pos);
                }
            }

            StmtKind::Expr(expr) => {
                self.analyze_expr(expr);
            }

            StmtKind::Block(statements) => {
                self.enter_scope();

                for stmt in statements {
                    self.analyze_stmt(stmt);
                }

                self.exit_scope();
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
                self.loop_depth += 1;
                self.analyze_stmt(body);
                self.loop_depth -= 1;
            }

            StmtKind::DoWhile { body, condition } => {
                self.loop_depth += 1;
                self.analyze_stmt(body);
                self.loop_depth -= 1;
                self.analyze_expr(condition);
            }

            StmtKind::Break => {
                if self.loop_depth == 0 {
                    self.push_error("'break' statement outside of a loop.", statement.pos);
                }
            }

            StmtKind::Continue => {
                if self.loop_depth == 0 {
                    self.push_error("'continue' statement outside of a loop.", statement.pos);
                }
            }

            StmtKind::For {
                init,
                condition,
                update,
                body,
            } => {
                self.enter_scope();

                if let Some(init) = init {
                    self.analyze_stmt(init);
                }

                if let Some(condition) = condition {
                    self.analyze_expr(condition);
                }

                if let Some(update) = update {
                    self.analyze_expr(update);
                }

                self.loop_depth += 1;
                self.analyze_stmt(body);
                self.loop_depth -= 1;

                self.exit_scope();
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

            ExprKind::New { class, args } => {
                let resolved_class = self.resolve_class_name(class);
                if !self.classes.contains_key(&resolved_class) {
                    self.push_error(
                        format!("Cannot instantiate undefined class '{}'.", class),
                        expression.pos,
                    );
                }
                for arg in args {
                    self.analyze_expr(arg);
                }
            }

            ExprKind::DynamicCast(expr) | ExprKind::Deref(expr) => {
                self.analyze_expr(expr);
            }

            ExprKind::AddressOf(expr) => {
                self.validate_lvalue(expr, "take address of");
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

            ExprKind::Assign { target, value } | ExprKind::CompoundAssign { target, value, .. } => {
                self.validate_lvalue(target, "assign to");
                self.analyze_expr(target);
                self.analyze_expr(value);
            }

            ExprKind::PrefixUpdate { expr, .. } | ExprKind::PostfixUpdate { expr, .. } => {
                self.validate_lvalue(expr, "modify");
                self.analyze_expr(expr);
            }

            ExprKind::Unary { expr, .. } => {
                self.analyze_expr(expr);
            }

            ExprKind::Binary { left, right, .. } => {
                self.analyze_expr(left);
                self.analyze_expr(right);
            }

            ExprKind::SelfRef => {
                if self.current_impl_target.is_none() {
                    self.push_error(
                        "'self' can only be used inside an impl method.",
                        expression.pos,
                    );
                }
            }

            ExprKind::IntLit(_)
            | ExprKind::FloatLit(_)
            | ExprKind::StringLit(_)
            | ExprKind::BoolLit(_) => {}
        }
    }

    fn validate_lvalue(&mut self, expr: &ExprNode, action: &str) {
        match &expr.kind {
            ExprKind::Variable(name) => {
                if let Some(info) = self.scopes.lookup(name)
                    && info.kind != Symbol::Variable
                {
                    self.push_error(
                        format!("Cannot {} non-variable '{}'.", action, name),
                        expr.pos,
                    );
                }
            }
            ExprKind::Field { object, name } => {
                if matches!(object.kind, ExprKind::SelfRef)
                    && let Some(cls) = &self.current_impl_target
                    && let Some(info) = self.classes.get(&self.resolve_class_name(cls))
                    && info.methods.contains_key(name)
                    && !info.fields.contains_key(name)
                {
                    self.push_error(format!("Cannot {} method '{}'.", action, name), expr.pos);
                }
            }
            ExprKind::Index { .. } | ExprKind::Deref(_) => {}
            _ => {
                self.push_error(format!("Invalid target to {}.", action), expr.pos);
            }
        }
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
            self.position.row, self.position.col, self.message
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

    fn function(name: &str, params: Vec<Param>, body: Option<StmtNode>) -> DeclNode {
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
        Node::new(StmtKind::Block(statements), location(1, 1))
    }

    fn variable_statement(name: &str, pos: Location) -> StmtNode {
        Node::new(
            StmtKind::Expr(Node::new(ExprKind::Variable(name.to_string()), pos)),
            pos,
        )
    }

    //function registration
    #[test]
    fn registers_function_successfully() {
        let mut analyzer = Analyzer::new();

        let program = vec![function("calculate", vec![], None)];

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

        let program = vec![function("employee", params, None)];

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

        let program = vec![function("employee", params, None)];

        analyzer.analyze(&program);

        assert!(!analyzer.errors().is_empty());
    }

    //identifier resolution
    #[test]
    fn reports_undefined_variable() {
        let mut analyzer = Analyzer::new();

        let body = block(vec![variable_statement("unknown", location(2, 5))]);

        let program = vec![function("main", vec![], Some(body))];

        analyzer.analyze(&program);

        assert!(!analyzer.errors().is_empty());
    }

    #[test]
    fn resolves_function_parameter() {
        let mut analyzer = Analyzer::new();

        let variable_pos = location(2, 10);

        let params = vec![Param {
            name: "age".to_string(),
            ty: Type::Int,
        }];

        let body = block(vec![variable_statement("age", variable_pos)]);

        let program = vec![function("employee", params, Some(body))];

        analyzer.analyze(&program);

        assert!(analyzer.errors().is_empty());

        assert!(analyzer.resolved_symbol(variable_pos).is_some());
    }

    //function call resolution
    #[test]
    fn resolves_function_declared_later() {
        let mut analyzer = Analyzer::new();

        let call_pos = location(2, 5);

        let call = Node::new(
            ExprKind::Call {
                callee: Box::new(Node::new(
                    ExprKind::Variable("calculate".to_string()),
                    call_pos,
                )),
                args: vec![],
            },
            call_pos,
        );

        let main_body = block(vec![Node::new(StmtKind::Expr(call), call_pos)]);

        let program = vec![
            function("main", vec![], Some(main_body)),
            function("calculate", vec![], None),
        ];

        analyzer.analyze(&program);

        assert!(analyzer.errors().is_empty());
    }

    #[test]
    fn resolves_builtin_writeln() {
        let mut analyzer = Analyzer::new();
        let program =
            crate::frontend::parser::parse("test", r#"fn void main() { writeln("hello"); }"#)
                .unwrap();

        analyzer.analyze(&program);
        assert!(analyzer.errors().is_empty());
    }

    #[test]
    fn validates_class_archetype_and_impl() {
        let mut analyzer = Analyzer::new();
        let program = crate::frontend::parser::parse(
            "test",
            r#"
            archetype Animal {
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
            }
            fn void main() {
                Dog d = new Dog();
            }
            "#,
        )
        .unwrap();

        analyzer.analyze(&program);
        assert!(analyzer.errors().is_empty(), "{:?}", analyzer.errors());
    }

    #[test]
    fn rejects_cyclic_inheritance_and_undefined_parent() {
        let mut analyzer = Analyzer::new();
        let program = crate::frontend::parser::parse(
            "test",
            r#"
            class A extends B {}
            class B extends A {}
            class C extends Missing {}
            "#,
        )
        .unwrap();

        analyzer.analyze(&program);
        assert!(analyzer.errors().len() >= 2);
    }

    #[test]
    fn rejects_missing_archetype_method_in_impl() {
        let mut analyzer = Analyzer::new();
        let program = crate::frontend::parser::parse(
            "test",
            r#"
            archetype Animal {
                fn void breathe();
                fn void move();
            }
            class Dog {}
            impl Animal for Dog {
                fn void move() {}
            }
            "#,
        )
        .unwrap();

        analyzer.analyze(&program);
        assert!(
            analyzer
                .errors()
                .iter()
                .any(|e| e.message.contains("missing method 'breathe'"))
        );
    }

    #[test]
    fn rejects_cyclic_type_alias_and_undefined_type() {
        let mut analyzer = Analyzer::new();
        let program = crate::frontend::parser::parse(
            "test",
            r#"
            alias A = B;
            alias B = A;
            fn void main() {
                Unknown x;
                int y = new Ghost();
            }
            "#,
        )
        .unwrap();

        analyzer.analyze(&program);
        assert!(
            analyzer
                .errors()
                .iter()
                .any(|e| e.message.contains("Cyclic type alias"))
        );
        assert!(
            analyzer
                .errors()
                .iter()
                .any(|e| e.message.contains("Undefined type 'Unknown'"))
        );
        assert!(
            analyzer
                .errors()
                .iter()
                .any(|e| e.message.contains("undefined class 'Ghost'"))
        );
    }

    #[test]
    fn validates_impl_regardless_of_declaration_order() {
        let mut analyzer = Analyzer::new();
        let program = crate::frontend::parser::parse(
            "test",
            r#"
            impl Animal for Dog {
                fn void move() {}
            }
            archetype Animal {
                fn void breathe();
            }
            class Dog {}
            "#,
        )
        .unwrap();

        analyzer.analyze(&program);
        assert!(
            analyzer
                .errors()
                .iter()
                .any(|e| e.message.contains("missing method 'breathe'"))
        );
    }

    #[test]
    fn rejects_archetype_impl_parameter_type_mismatch_and_allows_alias_equivalent_return() {
        let mut analyzer = Analyzer::new();
        let program = crate::frontend::parser::parse(
            "test",
            r#"
            alias num = int;
            archetype A {
                fn void move(int x);
                fn int count();
            }
            class C {}
            impl A for C {
                fn void move(string x) {}
                fn num count() { return 1; }
            }
            "#,
        )
        .unwrap();

        analyzer.analyze(&program);
        assert_eq!(analyzer.errors().len(), 1, "{:?}", analyzer.errors());
        assert!(
            analyzer.errors()[0]
                .message
                .contains("Parameter 1 of method 'move'")
        );
    }

    #[test]
    fn scopes_local_type_aliases_and_resolves_aliases_in_new_and_extends() {
        let mut analyzer = Analyzer::new();
        let program = crate::frontend::parser::parse(
            "test",
            r#"
            class Dog {}
            alias Puppy = Dog;
            class Tiny extends Puppy {}
            fn void f() {
                {
                    alias Local = int;
                }
                Puppy p = new Puppy();
            }
            fn void g() {
                Local x;
            }
            "#,
        )
        .unwrap();

        analyzer.analyze(&program);
        assert_eq!(analyzer.errors().len(), 1, "{:?}", analyzer.errors());
        assert!(
            analyzer.errors()[0]
                .message
                .contains("Undefined type 'Local'")
        );
    }

    #[test]
    fn rejects_break_and_continue_outside_loops() {
        let mut analyzer = Analyzer::new();
        let program = crate::frontend::parser::parse(
            "test",
            r#"
            fn void main() {
                break;
                continue;
            }
            "#,
        )
        .unwrap();

        analyzer.analyze(&program);
        assert!(
            analyzer
                .errors()
                .iter()
                .any(|e| e.message.contains("'break' statement outside of a loop"))
        );
        assert!(
            analyzer
                .errors()
                .iter()
                .any(|e| e.message.contains("'continue' statement outside of a loop"))
        );
    }

    #[test]
    fn allows_break_and_continue_inside_loops() {
        let mut analyzer = Analyzer::new();
        let program = crate::frontend::parser::parse(
            "test",
            r#"
            fn void main() {
                int i = 0;
                while (i < 10) {
                    i++;
                    if (i == 5) {
                        continue;
                    }
                    break;
                }
                for (int j = 0; j < 3; j++) {
                    break;
                }
            }
            "#,
        )
        .unwrap();

        analyzer.analyze(&program);
        assert!(analyzer.errors().is_empty(), "{:?}", analyzer.errors());
    }

    #[test]
    fn rejects_self_outside_impl_and_allows_inside_impl() {
        let mut analyzer = Analyzer::new();
        let program = crate::frontend::parser::parse(
            "test",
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
                self;
            }
            "#,
        )
        .unwrap();

        analyzer.analyze(&program);
        assert_eq!(analyzer.errors().len(), 1);
        assert!(
            analyzer.errors()[0]
                .message
                .contains("'self' can only be used inside an impl method")
        );
    }

    #[test]
    fn rejects_invalid_update_target() {
        let mut analyzer = Analyzer::new();
        let body = block(vec![Node::new(
            StmtKind::Expr(Node::new(
                ExprKind::PrefixUpdate {
                    op: crate::frontend::parser::ast::UpdateOp::Inc,
                    expr: Box::new(Node::new(ExprKind::IntLit(1), location(2, 5))),
                },
                location(2, 5),
            )),
            location(2, 5),
        )]);
        let program = vec![function("main", vec![], Some(body))];

        analyzer.analyze(&program);
        assert!(
            analyzer
                .errors()
                .iter()
                .any(|e| e.message.contains("Invalid target to modify"))
        );
    }

    #[test]
    fn rejects_assigning_to_functions_classes_methods_and_address_of_literal() {
        let mut analyzer = Analyzer::new();
        let program = crate::frontend::parser::parse(
            "test",
            r#"
            class Dog {}
            impl Dog {
                fn void bark() {}
                fn void test() {
                    self.bark = 1;
                }
            }
            fn int f() {
                f = 1;
                return 0;
            }
            fn void main() {
                writeln = 1;
                Dog = 1;
            }
            "#,
        )
        .unwrap();

        analyzer.analyze(&program);
        let msgs: Vec<&str> = analyzer
            .errors()
            .iter()
            .map(|e| e.message.as_str())
            .collect();
        assert!(
            msgs.iter()
                .any(|m| m.contains("Cannot assign to method 'bark'"))
        );
        assert!(
            msgs.iter()
                .any(|m| m.contains("Cannot assign to non-variable 'f'"))
        );
        assert!(
            msgs.iter()
                .any(|m| m.contains("Cannot assign to non-variable 'writeln'"))
        );
        assert!(
            msgs.iter()
                .any(|m| m.contains("Cannot assign to non-variable 'Dog'"))
        );

        let mut addr_analyzer = Analyzer::new();
        let body = block(vec![Node::new(
            StmtKind::Expr(Node::new(
                ExprKind::AddressOf(Box::new(Node::new(ExprKind::IntLit(1), location(2, 5)))),
                location(2, 5),
            )),
            location(2, 5),
        )]);
        addr_analyzer.analyze(&vec![function("main", vec![], Some(body))]);
        assert!(
            addr_analyzer
                .errors()
                .iter()
                .any(|e| e.message.contains("Invalid target to take address of"))
        );
    }

    #[test]
    fn analyzes_archetype_method_bodies_for_control_flow_and_self() {
        let mut analyzer = Analyzer::new();
        let program = crate::frontend::parser::parse(
            "test",
            r#"
            archetype Animal {
                fn void move() {
                    self;
                    break;
                    writeln = 1;
                }
            }
            "#,
        )
        .unwrap();

        analyzer.analyze(&program);
        let msgs: Vec<&str> = analyzer
            .errors()
            .iter()
            .map(|e| e.message.as_str())
            .collect();
        assert!(
            msgs.iter()
                .any(|m| m.contains("'self' can only be used inside an impl method"))
        );
        assert!(
            msgs.iter()
                .any(|m| m.contains("'break' statement outside of a loop"))
        );
        assert!(
            msgs.iter()
                .any(|m| m.contains("Cannot assign to non-variable 'writeln'"))
        );
    }
}
