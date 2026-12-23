use miette::{Diagnostic, NamedSource, Report, SourceOffset, SourceSpan};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use thiserror::Error;
use utils::Location;

use crate::frontend::parser::ast::{
    ArchetypeDecl, BinaryOp, ClassDecl, CompoundAssignOp, DeclKind, DeclNode, ExprKind, ExprNode,
    FunctionDecl, ImplDecl, Node, Program, StmtKind, StmtNode, Type, UnaryOp,
};

use super::scope::ScopeArena;
use super::symbol::{Symbol, SymbolId, SymbolInfo, Value};
use super::types::{ExprType, FunctionSig, format_type};

/// Semantic error reported by the analyzer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticError {
    pub message: String,
    pub position: Location,
}

#[derive(Error, Debug, Diagnostic)]
#[error("{message}")]
#[diagnostic(code(semantic::error))]
struct SemanticDiagnostic {
    message: String,
    #[source_code]
    src: Arc<NamedSource<String>>,
    #[label("semantic error")]
    span: SourceSpan,
}

#[derive(Error, Debug, Diagnostic)]
#[error("{message}")]
#[diagnostic(code(semantic::error))]
struct SemanticPlainDiagnostic {
    message: String,
}

impl SemanticError {
    /// Converts this semantic error into a miette [`Report`] anchored to `source`.
    pub fn to_report(&self, name: &str, source: &str) -> Report {
        self.to_report_with_source(Arc::new(NamedSource::new(name, source.to_string())), source)
    }

    fn to_report_with_source(&self, src: Arc<NamedSource<String>>, source: &str) -> Report {
        if self.position == (Location { row: 0, col: 0 }) {
            return Report::new(SemanticPlainDiagnostic {
                message: self.message.clone(),
            });
        }
        let offset = SourceOffset::from_location(
            source,
            self.position.row as usize,
            self.position.col as usize,
        );
        let len = token_span_len(source, offset.offset());
        Report::new(SemanticDiagnostic {
            message: self.message.clone(),
            src,
            span: SourceSpan::new(offset, len),
        })
    }
}

fn token_span_len(source: &str, start: usize) -> usize {
    let Some(rest) = source.get(start..) else {
        return 1;
    };
    let ident_len: usize = rest
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .map(char::len_utf8)
        .sum();
    if ident_len > 0 { ident_len } else { 1 }
}

#[derive(Debug, Clone)]
struct ClassInfo {
    extends: Option<String>,
    fields: HashMap<String, Type>,
    field_order: Vec<String>,
    methods: HashMap<String, FunctionSig>,
    implements: HashSet<String>,
}

#[derive(Debug, Clone)]
struct ArchetypeInfo {
    methods: HashMap<String, FunctionSig>,
}

/// Performs semantic analysis on a Zara program.
pub struct Analyzer {
    scopes: ScopeArena,
    resolutions: HashMap<Location, SymbolId>,
    decl_resolutions: HashMap<(Location, String), SymbolId>,
    renameable_symbols: HashSet<SymbolId>,
    next_symbol_id: u32,
    errors: Vec<SemanticError>,
    classes: HashMap<String, ClassInfo>,
    archetypes: HashMap<String, ArchetypeInfo>,
    functions: HashMap<String, FunctionSig>,
    type_aliases: Vec<HashMap<String, Type>>,
    builtins: HashSet<String>,
    current_return_type: Option<Type>,
    current_impl_target: Option<String>,
    loop_depth: usize,
}

impl Analyzer {
    pub fn new() -> Self {
        let mut analyzer = Self {
            scopes: ScopeArena::new(),
            resolutions: HashMap::new(),
            decl_resolutions: HashMap::new(),
            renameable_symbols: HashSet::new(),
            next_symbol_id: 0,
            errors: Vec::new(),
            classes: HashMap::new(),
            archetypes: HashMap::new(),
            functions: HashMap::new(),
            type_aliases: vec![HashMap::new()],
            builtins: HashSet::new(),
            current_return_type: None,
            current_impl_target: None,
            loop_depth: 0,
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
        let id = self.next_id();
        let is_var = kind == Symbol::Variable;
        let info = SymbolInfo {
            id,
            kind,
            data_type,
            value: None::<Value>,
            position,
        };

        let inserted = self.scopes.declare(name.clone(), info);
        if inserted && is_var {
            self.decl_resolutions.insert((position, name), id);
            self.renameable_symbols.insert(id);
        }
        inserted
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
                    let prev_target = self.current_impl_target.take();
                    self.current_impl_target = Some(self.resolve_class_name(&impl_decl.target));
                    for method_node in &impl_decl.methods {
                        self.analyze_function(&method_node.kind, method_node.pos);
                    }
                    self.current_impl_target = prev_target;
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
                self.functions.insert(
                    function.name.clone(),
                    FunctionSig {
                        params: function.params.iter().map(|p| p.ty.clone()).collect(),
                        return_type: function.return_type.clone(),
                    },
                );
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
                        field_order: Vec::new(),
                        methods: HashMap::new(),
                        implements: HashSet::new(),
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
        let mut field_order = Vec::new();
        for field in &class.fields {
            self.validate_type(&field.ty, position);
            if matches!(self.resolve_type(&field.ty), Type::Void) {
                self.push_error(
                    format!(
                        "Field '{}' in class '{}' cannot have type 'void'.",
                        field.name, class.name
                    ),
                    position,
                );
            }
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
            } else {
                field_order.push(field.name.clone());
            }
        }

        if let Some(info) = self.classes.get_mut(&class.name) {
            info.fields = fields;
            info.field_order = field_order;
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

        if let Some(arch_name) = &arch_name_opt
            && let Some(class_info) = self.classes.get_mut(&target_name)
        {
            class_info.implements.insert(arch_name.clone());
        }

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
        let prev_return_type = self.current_return_type.take();
        let prev_loop_depth = self.loop_depth;
        self.current_return_type = Some(self.resolve_type(&function.return_type));
        self.loop_depth = 0;

        self.enter_scope();

        for parameter in &function.params {
            self.validate_type(&parameter.ty, function_position);
            if matches!(self.resolve_type(&parameter.ty), Type::Void) {
                self.push_error(
                    format!(
                        "Parameter '{}' in function '{}' cannot have type 'void'.",
                        parameter.name, function.name
                    ),
                    function_position,
                );
            }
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
        self.current_return_type = prev_return_type;
        self.loop_depth = prev_loop_depth;
    }

    /// Resolves an identifier against the current scope and its parents.
    fn resolve_name(&mut self, name: &str, position: Location) -> Option<SymbolInfo> {
        match self.scopes.lookup(name) {
            Some(info) => {
                self.resolutions.insert(position, info.id);
                Some(info)
            }
            None => {
                self.errors.push(SemanticError {
                    message: format!("Undefined identifier '{}'.", name),
                    position,
                });
                None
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

    fn declare_var(&mut self, ty: &Type, name: &str, init: Option<&ExprNode>, pos: Location) {
        let resolved_ty = self.resolve_type(ty);
        if matches!(resolved_ty, Type::Void) {
            self.push_error(format!("Variable '{}' cannot have type 'void'.", name), pos);
        }

        // Analyze the initializer before introducing the new name.
        if let Some(expr) = init {
            let init_ty = self.analyze_expr(expr);
            if !matches!(resolved_ty, Type::Void) && !self.is_assignable(&resolved_ty, &init_ty) {
                self.push_error(
                    format!(
                        "Type mismatch in initialization of '{}': expected '{}', found '{}'.",
                        name,
                        format_type(&resolved_ty),
                        init_ty
                    ),
                    expr.pos,
                );
            }
        }

        if !self.declare_symbol(name.to_string(), Symbol::Variable, ty.clone(), pos) {
            self.push_error(
                format!("Variable '{}' is already declared in this scope.", name),
                pos,
            );
        }
    }

    fn check_condition(&mut self, condition: &ExprNode) {
        let cond_ty = self.analyze_expr(condition);
        if !cond_ty.is_unknown() && !cond_ty.is_bool() {
            self.push_error(
                format!("Condition must be 'bool', found '{}'.", cond_ty),
                condition.pos,
            );
        }
    }

    /// Analyzes statements recursively.
    fn analyze_stmt(&mut self, statement: &StmtNode) {
        match &statement.kind {
            StmtKind::Empty => {}

            StmtKind::Return(expr) => {
                let expected = self.current_return_type.clone();
                match (expected, expr) {
                    (Some(Type::Void), Some(expr)) => {
                        self.analyze_expr(expr);
                        self.push_error("Cannot return a value from a 'void' function.", expr.pos);
                    }
                    (Some(Type::Void), None) => {}
                    (Some(expected_ty), None) => {
                        self.push_error(
                            format!(
                                "Expected return value of type '{}', found 'void'.",
                                format_type(&expected_ty)
                            ),
                            statement.pos,
                        );
                    }
                    (Some(expected_ty), Some(expr)) => {
                        let actual_ty = self.analyze_expr(expr);
                        if !self.is_assignable(&expected_ty, &actual_ty) {
                            self.push_error(
                                format!(
                                    "Return type mismatch: expected '{}', found '{}'.",
                                    format_type(&expected_ty),
                                    actual_ty
                                ),
                                expr.pos,
                            );
                        }
                    }
                    (None, Some(expr)) => {
                        self.analyze_expr(expr);
                    }
                    (None, None) => {}
                }
            }

            StmtKind::VarDecl { ty, name, init } => {
                self.validate_type(ty, statement.pos);
                self.declare_var(ty, name, init.as_ref(), statement.pos);
            }

            StmtKind::VarDecls { ty, decls } => {
                self.validate_type(ty, statement.pos);
                for declaration in decls {
                    self.declare_var(
                        ty,
                        &declaration.name,
                        declaration.init.as_ref(),
                        statement.pos,
                    );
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
                self.check_condition(condition);
                self.analyze_stmt(then_branch);

                if let Some(branch) = else_branch {
                    self.analyze_stmt(branch);
                }
            }

            StmtKind::While { condition, body } => {
                self.check_condition(condition);
                self.loop_depth += 1;
                self.analyze_stmt(body);
                self.loop_depth -= 1;
            }

            StmtKind::DoWhile { body, condition } => {
                self.loop_depth += 1;
                self.analyze_stmt(body);
                self.loop_depth -= 1;
                self.check_condition(condition);
            }

            StmtKind::Break => {
                if self.loop_depth == 0 {
                    self.push_error("'break' can only be used inside a loop.", statement.pos);
                }
            }

            StmtKind::Continue => {
                if self.loop_depth == 0 {
                    self.push_error("'continue' can only be used inside a loop.", statement.pos);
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
                    self.check_condition(condition);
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

    /// Traverses expressions, resolves references, and computes expression types.
    fn analyze_expr(&mut self, expression: &ExprNode) -> ExprType {
        match &expression.kind {
            ExprKind::IntLit(_) => ExprType::Known(Type::Int),
            ExprKind::FloatLit(_) => ExprType::Known(Type::Float),
            ExprKind::StringLit(_) => ExprType::Known(Type::String),
            ExprKind::BoolLit(_) => ExprType::Known(Type::Bool),

            ExprKind::SelfRef => match &self.current_impl_target {
                Some(target) => ExprType::Known(Type::Named(target.clone())),
                None => {
                    self.push_error(
                        "'self' can only be used inside an impl block.",
                        expression.pos,
                    );
                    ExprType::Unknown
                }
            },

            ExprKind::Variable(name) => match self.resolve_name(name, expression.pos) {
                Some(info) => match info.kind {
                    Symbol::Variable => ExprType::Known(self.resolve_type(&info.data_type)),
                    Symbol::Function => {
                        if self.builtins.contains(name) {
                            ExprType::BuiltinVariadic
                        } else if let Some(sig) = self.functions.get(name) {
                            ExprType::Function(sig.clone())
                        } else {
                            ExprType::Unknown
                        }
                    }
                    _ => {
                        self.push_error(
                            format!("'{}' is a type, not a value.", name),
                            expression.pos,
                        );
                        ExprType::Unknown
                    }
                },
                None => ExprType::Unknown,
            },

            ExprKind::Call { callee, args } => {
                let callee_ty = self.analyze_expr(callee);
                let arg_tys: Vec<ExprType> = args.iter().map(|a| self.analyze_expr(a)).collect();

                match callee_ty {
                    ExprType::BuiltinVariadic => {
                        for (arg, arg_ty) in args.iter().zip(arg_tys.iter()) {
                            if matches!(arg_ty, ExprType::Known(Type::Void)) {
                                self.push_error(
                                    "Cannot pass 'void' expression to built-in function.",
                                    arg.pos,
                                );
                            }
                        }
                        ExprType::Known(Type::Void)
                    }
                    ExprType::Function(sig) => {
                        if arg_tys.len() != sig.params.len() {
                            self.push_error(
                                format!(
                                    "Function expects {} argument(s), got {}.",
                                    sig.params.len(),
                                    arg_tys.len()
                                ),
                                expression.pos,
                            );
                        }
                        for (idx, ((arg, arg_ty), param_ty)) in args
                            .iter()
                            .zip(arg_tys.iter())
                            .zip(sig.params.iter())
                            .enumerate()
                        {
                            let resolved_param = self.resolve_type(param_ty);
                            if !self.is_assignable(&resolved_param, arg_ty) {
                                self.push_error(
                                    format!(
                                        "Argument {} type mismatch: expected '{}', found '{}'.",
                                        idx + 1,
                                        format_type(&resolved_param),
                                        arg_ty
                                    ),
                                    arg.pos,
                                );
                            }
                        }
                        ExprType::Known(self.resolve_type(&sig.return_type))
                    }
                    ExprType::Unknown => ExprType::Unknown,
                    other => {
                        self.push_error(
                            format!("Expression of type '{}' is not callable.", other),
                            callee.pos,
                        );
                        ExprType::Unknown
                    }
                }
            }

            ExprKind::Field { object, name } => {
                let obj_ty = self.analyze_expr(object);
                let base_name = match &obj_ty {
                    ExprType::Known(Type::Named(n)) | ExprType::NewInstance(n) => Some(n.as_str()),
                    ExprType::Known(Type::Pointer(inner)) => match inner.as_ref() {
                        Type::Named(n) => Some(n.as_str()),
                        _ => None,
                    },
                    ExprType::Unknown | ExprType::Dynamic => return ExprType::Unknown,
                    _ => None,
                };

                let Some(type_name) = base_name else {
                    self.push_error(
                        format!("Cannot access member '{}' on type '{}'.", name, obj_ty),
                        expression.pos,
                    );
                    return ExprType::Unknown;
                };

                if self.classes.contains_key(type_name) {
                    if let Some(field_ty) = self.lookup_class_field(type_name, name) {
                        return ExprType::Known(self.resolve_type(&field_ty));
                    }
                    if let Some(method_sig) = self.lookup_class_method(type_name, name) {
                        return ExprType::Function(method_sig);
                    }
                    self.push_error(
                        format!(
                            "Class '{}' has no field or method named '{}'.",
                            type_name, name
                        ),
                        expression.pos,
                    );
                    ExprType::Unknown
                } else if let Some(arch) = self.archetypes.get(type_name) {
                    if let Some(method_sig) = arch.methods.get(name) {
                        return ExprType::Function(method_sig.clone());
                    }
                    self.push_error(
                        format!("Archetype '{}' has no method named '{}'.", type_name, name),
                        expression.pos,
                    );
                    ExprType::Unknown
                } else {
                    self.push_error(
                        format!("Type '{}' has no fields or methods.", type_name),
                        expression.pos,
                    );
                    ExprType::Unknown
                }
            }

            ExprKind::New { class, args } => {
                let resolved_class = self.resolve_class_name(class);
                let arg_tys: Vec<ExprType> = args.iter().map(|a| self.analyze_expr(a)).collect();

                if !self.classes.contains_key(&resolved_class) {
                    self.push_error(
                        format!("Cannot instantiate undefined class '{}'.", class),
                        expression.pos,
                    );
                    return ExprType::Unknown;
                }

                if !args.is_empty() {
                    let field_tys = self.collect_class_fields(&resolved_class);
                    if arg_tys.len() != field_tys.len() {
                        self.push_error(
                            format!(
                                "Constructor for '{}' expects {} argument(s), got {}.",
                                resolved_class,
                                field_tys.len(),
                                arg_tys.len()
                            ),
                            expression.pos,
                        );
                    }
                    for (idx, ((arg, arg_ty), field_ty)) in args
                        .iter()
                        .zip(arg_tys.iter())
                        .zip(field_tys.iter())
                        .enumerate()
                    {
                        let resolved_field = self.resolve_type(field_ty);
                        if !self.is_assignable(&resolved_field, arg_ty) {
                            self.push_error(
                                format!(
                                    "Constructor argument {} for '{}' type mismatch: expected '{}', found '{}'.",
                                    idx + 1,
                                    resolved_class,
                                    format_type(&resolved_field),
                                    arg_ty
                                ),
                                arg.pos,
                            );
                        }
                    }
                }

                ExprType::NewInstance(resolved_class)
            }

            ExprKind::DynamicCast(expr) => {
                let inner_ty = self.analyze_expr(expr);
                match &inner_ty {
                    ExprType::Known(Type::Named(_))
                    | ExprType::NewInstance(_)
                    | ExprType::Dynamic
                    | ExprType::Unknown => ExprType::Dynamic,
                    ExprType::Known(Type::Pointer(inner))
                        if matches!(inner.as_ref(), Type::Named(_)) =>
                    {
                        ExprType::Dynamic
                    }
                    _ => {
                        self.push_error(
                            format!(
                                "'dynamic_cast' requires a class or archetype pointer, found '{}'.",
                                inner_ty
                            ),
                            expr.pos,
                        );
                        ExprType::Unknown
                    }
                }
            }

            ExprKind::Deref(expr) => {
                let inner_ty = self.analyze_expr(expr);
                match inner_ty {
                    ExprType::Known(Type::Pointer(target)) => ExprType::Known(*target),
                    ExprType::Unknown => ExprType::Unknown,
                    other => {
                        self.push_error(
                            format!("Cannot dereference non-pointer type '{}'.", other),
                            expression.pos,
                        );
                        ExprType::Unknown
                    }
                }
            }

            ExprKind::AddressOf(expr) => {
                let inner_ty = self.analyze_expr(expr);
                if !self.is_lvalue(expr) {
                    self.push_error(
                        "Cannot take address of non-lvalue expression.",
                        expression.pos,
                    );
                    return ExprType::Unknown;
                }
                match inner_ty {
                    ExprType::Known(ty) => ExprType::Known(Type::Pointer(Box::new(ty))),
                    ExprType::Unknown => ExprType::Unknown,
                    other => {
                        self.push_error(
                            format!("Cannot take address of expression of type '{}'.", other),
                            expression.pos,
                        );
                        ExprType::Unknown
                    }
                }
            }

            ExprKind::Index { array, index } => {
                let array_ty = self.analyze_expr(array);
                let index_ty = self.analyze_expr(index);

                if !index_ty.is_unknown() && !matches!(index_ty, ExprType::Known(Type::Int)) {
                    self.push_error(
                        format!("Array index must be 'int', found '{}'.", index_ty),
                        index.pos,
                    );
                }

                match array_ty {
                    ExprType::Known(Type::Array(elem, _)) => ExprType::Known(*elem),
                    ExprType::Unknown => ExprType::Unknown,
                    other => {
                        self.push_error(
                            format!("Cannot index into non-array type '{}'.", other),
                            array.pos,
                        );
                        ExprType::Unknown
                    }
                }
            }

            ExprKind::ArrayLit(elements) => {
                if elements.is_empty() {
                    return ExprType::EmptyArray;
                }
                let elem_tys: Vec<ExprType> =
                    elements.iter().map(|e| self.analyze_expr(e)).collect();
                let Some(first_ty) = elem_tys.iter().find(|t| !t.is_unknown()).cloned() else {
                    return ExprType::Unknown;
                };
                let ExprType::Known(ref expected_elem) = first_ty else {
                    return ExprType::Unknown;
                };

                for (elem, elem_ty) in elements.iter().zip(elem_tys.iter()) {
                    if !self.is_assignable(expected_elem, elem_ty) {
                        self.push_error(
                            format!(
                                "Array literal element type mismatch: expected '{}', found '{}'.",
                                format_type(expected_elem),
                                elem_ty
                            ),
                            elem.pos,
                        );
                    }
                }

                ExprType::Known(Type::Array(
                    Box::new(expected_elem.clone()),
                    Some(elements.len()),
                ))
            }

            ExprKind::Assign { target, value } => {
                let target_ty = self.analyze_expr(target);
                let value_ty = self.analyze_expr(value);

                if !self.is_lvalue(target) {
                    self.push_error("Invalid assignment target.", target.pos);
                    return ExprType::Unknown;
                }

                if let ExprType::Known(ref expected) = target_ty
                    && !self.is_assignable(expected, &value_ty)
                {
                    self.push_error(
                        format!(
                            "Cannot assign '{}' to '{}'.",
                            value_ty,
                            format_type(expected)
                        ),
                        expression.pos,
                    );
                }

                target_ty
            }

            ExprKind::CompoundAssign { op, target, value } => {
                let target_ty = self.analyze_expr(target);
                let value_ty = self.analyze_expr(value);

                if !self.is_lvalue(target) {
                    self.push_error("Invalid assignment target.", target.pos);
                    return ExprType::Unknown;
                }

                if !target_ty.is_unknown() && !value_ty.is_unknown() {
                    let valid = match op {
                        CompoundAssignOp::Add => {
                            (target_ty.is_numeric() && target_ty == value_ty)
                                || (matches!(target_ty, ExprType::Known(Type::String))
                                    && matches!(value_ty, ExprType::Known(Type::String)))
                        }
                        CompoundAssignOp::Sub | CompoundAssignOp::Mul | CompoundAssignOp::Div => {
                            target_ty.is_numeric() && target_ty == value_ty
                        }
                    };
                    if !valid {
                        self.push_error(
                            format!(
                                "Compound assignment cannot be applied to '{}' and '{}'.",
                                target_ty, value_ty
                            ),
                            expression.pos,
                        );
                    }
                }

                target_ty
            }

            ExprKind::PrefixUpdate { expr, .. } | ExprKind::PostfixUpdate { expr, .. } => {
                let inner_ty = self.analyze_expr(expr);
                if !self.is_lvalue(expr) {
                    self.push_error("Increment/decrement operand must be an lvalue.", expr.pos);
                    return ExprType::Unknown;
                }
                if !inner_ty.is_unknown() && !inner_ty.is_numeric() {
                    self.push_error(
                        format!("Cannot apply increment/decrement to type '{}'.", inner_ty),
                        expression.pos,
                    );
                    return ExprType::Unknown;
                }
                inner_ty
            }

            ExprKind::Unary { op, expr } => {
                let inner_ty = self.analyze_expr(expr);
                if inner_ty.is_unknown() {
                    return match op {
                        UnaryOp::Not => ExprType::Known(Type::Bool),
                        UnaryOp::Pos | UnaryOp::Neg => ExprType::Unknown,
                    };
                }
                match op {
                    UnaryOp::Pos | UnaryOp::Neg => {
                        if !inner_ty.is_numeric() {
                            self.push_error(
                                format!("Unary operator cannot be applied to type '{}'.", inner_ty),
                                expression.pos,
                            );
                            ExprType::Unknown
                        } else {
                            inner_ty
                        }
                    }
                    UnaryOp::Not => {
                        if !inner_ty.is_bool() {
                            self.push_error(
                                format!("Logical '!' requires 'bool', found '{}'.", inner_ty),
                                expression.pos,
                            );
                        }
                        ExprType::Known(Type::Bool)
                    }
                }
            }

            ExprKind::Binary { op, left, right } => {
                let left_ty = self.analyze_expr(left);
                let right_ty = self.analyze_expr(right);

                let is_comparison = matches!(
                    op,
                    BinaryOp::Eq
                        | BinaryOp::Ne
                        | BinaryOp::Lt
                        | BinaryOp::Le
                        | BinaryOp::Gt
                        | BinaryOp::Ge
                );

                if left_ty.is_unknown() || right_ty.is_unknown() {
                    return if is_comparison {
                        ExprType::Known(Type::Bool)
                    } else {
                        ExprType::Unknown
                    };
                }

                match op {
                    BinaryOp::Add => {
                        if left_ty.is_numeric() && left_ty == right_ty {
                            left_ty
                        } else if matches!(left_ty, ExprType::Known(Type::String))
                            && matches!(right_ty, ExprType::Known(Type::String))
                        {
                            ExprType::Known(Type::String)
                        } else {
                            self.push_error(
                                format!(
                                    "Operator '+' cannot be applied to '{}' and '{}'.",
                                    left_ty, right_ty
                                ),
                                expression.pos,
                            );
                            ExprType::Unknown
                        }
                    }
                    BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div => {
                        if left_ty.is_numeric() && left_ty == right_ty {
                            left_ty
                        } else {
                            let sym = match op {
                                BinaryOp::Sub => "-",
                                BinaryOp::Mul => "*",
                                BinaryOp::Div => "/",
                                _ => unreachable!(),
                            };
                            self.push_error(
                                format!(
                                    "Operator '{}' cannot be applied to '{}' and '{}'.",
                                    sym, left_ty, right_ty
                                ),
                                expression.pos,
                            );
                            ExprType::Unknown
                        }
                    }
                    BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                        if !(left_ty.is_numeric() && left_ty == right_ty) {
                            self.push_error(
                                format!(
                                    "Comparison operator cannot be applied to '{}' and '{}'.",
                                    left_ty, right_ty
                                ),
                                expression.pos,
                            );
                        }
                        ExprType::Known(Type::Bool)
                    }
                    BinaryOp::Eq | BinaryOp::Ne => {
                        if !self.are_comparable(&left_ty, &right_ty) {
                            self.push_error(
                                format!(
                                    "Cannot compare '{}' and '{}' for equality.",
                                    left_ty, right_ty
                                ),
                                expression.pos,
                            );
                        }
                        ExprType::Known(Type::Bool)
                    }
                }
            }
        }
    }

    fn is_lvalue(&self, expr: &ExprNode) -> bool {
        matches!(
            expr.kind,
            ExprKind::Variable(_)
                | ExprKind::Field { .. }
                | ExprKind::Index { .. }
                | ExprKind::Deref(_)
        )
    }

    fn is_class_or_subclass(&self, child: &str, ancestor: &str) -> bool {
        let mut seen = HashSet::new();
        let mut current = Some(child.to_string());
        while let Some(name) = current {
            if name == ancestor {
                return true;
            }
            if !seen.insert(name.clone()) {
                break;
            }
            current = self.classes.get(&name).and_then(|c| c.extends.clone());
        }
        false
    }

    fn class_implements(&self, class_name: &str, arch_name: &str) -> bool {
        let mut seen = HashSet::new();
        let mut current = Some(class_name.to_string());
        while let Some(name) = current {
            if !seen.insert(name.clone()) {
                break;
            }
            if let Some(info) = self.classes.get(&name) {
                if info.implements.contains(arch_name) {
                    return true;
                }
                current = info.extends.clone();
            } else {
                break;
            }
        }
        false
    }

    fn lookup_class_field(&self, class_name: &str, field_name: &str) -> Option<Type> {
        let mut seen = HashSet::new();
        let mut current = Some(class_name.to_string());
        while let Some(name) = current {
            if !seen.insert(name.clone()) {
                break;
            }
            let info = self.classes.get(&name)?;
            if let Some(ty) = info.fields.get(field_name) {
                return Some(ty.clone());
            }
            current = info.extends.clone();
        }
        None
    }

    fn lookup_class_method(&self, class_name: &str, method_name: &str) -> Option<FunctionSig> {
        let mut seen = HashSet::new();
        let mut current = Some(class_name.to_string());
        while let Some(name) = current {
            if !seen.insert(name.clone()) {
                break;
            }
            let info = self.classes.get(&name)?;
            if let Some(sig) = info.methods.get(method_name) {
                return Some(sig.clone());
            }
            current = info.extends.clone();
        }
        None
    }

    fn collect_class_fields(&self, class_name: &str) -> Vec<Type> {
        let mut chain = Vec::new();
        let mut seen = HashSet::new();
        let mut current = Some(class_name.to_string());
        while let Some(name) = current {
            if !seen.insert(name.clone()) {
                break;
            }
            if let Some(info) = self.classes.get(&name) {
                chain.push(name);
                current = info.extends.clone();
            } else {
                break;
            }
        }
        let mut result = Vec::new();
        for name in chain.into_iter().rev() {
            if let Some(info) = self.classes.get(&name) {
                for field_name in &info.field_order {
                    if let Some(ty) = info.fields.get(field_name) {
                        result.push(ty.clone());
                    }
                }
            }
        }
        result
    }

    fn is_named_compatible(&self, sub: &str, sup: &str) -> bool {
        sub == sup || self.is_class_or_subclass(sub, sup) || self.class_implements(sub, sup)
    }

    fn is_assignable(&self, expected: &Type, actual: &ExprType) -> bool {
        let expected = self.resolve_type(expected);
        match actual {
            ExprType::Unknown => true,
            ExprType::Dynamic => matches!(expected, Type::Named(_) | Type::Pointer(_)),
            ExprType::EmptyArray => matches!(expected, Type::Array(_, None | Some(0))),
            ExprType::NewInstance(class_name) => match &expected {
                Type::Named(target) => self.is_named_compatible(class_name, target),
                Type::Pointer(inner) => match inner.as_ref() {
                    Type::Named(target) => self.is_named_compatible(class_name, target),
                    _ => false,
                },
                _ => false,
            },
            ExprType::Known(actual_ty) => {
                let actual_ty = self.resolve_type(actual_ty);
                if expected == actual_ty {
                    return true;
                }
                match (&expected, &actual_ty) {
                    (Type::Named(exp_name), Type::Named(act_name)) => {
                        self.is_named_compatible(act_name, exp_name)
                    }
                    (Type::Pointer(exp_inner), Type::Pointer(act_inner)) => {
                        match (exp_inner.as_ref(), act_inner.as_ref()) {
                            (Type::Named(exp_name), Type::Named(act_name)) => {
                                self.is_named_compatible(act_name, exp_name)
                            }
                            _ => false,
                        }
                    }
                    (Type::Array(exp_elem, exp_size), Type::Array(act_elem, act_size)) => {
                        exp_elem == act_elem && (exp_size.is_none() || exp_size == act_size)
                    }
                    _ => false,
                }
            }
            ExprType::Function(_) | ExprType::BuiltinVariadic => false,
        }
    }

    fn are_comparable(&self, left: &ExprType, right: &ExprType) -> bool {
        match (left, right) {
            (ExprType::Unknown, _) | (_, ExprType::Unknown) => true,
            (ExprType::Known(Type::Void), _) | (_, ExprType::Known(Type::Void)) => false,
            (ExprType::Known(l), ExprType::Known(r)) => {
                self.is_assignable(l, right) || self.is_assignable(r, left)
            }
            (ExprType::Dynamic, ExprType::Known(t)) | (ExprType::Known(t), ExprType::Dynamic) => {
                matches!(t, Type::Named(_) | Type::Pointer(_))
            }
            (ExprType::NewInstance(_), ExprType::Known(t))
            | (ExprType::Known(t), ExprType::NewInstance(_)) => {
                self.is_assignable(t, left) || self.is_assignable(t, right)
            }
            _ => false,
        }
    }

    pub fn print_errors(&self) {
        for error in &self.errors {
            eprintln!("{}", error);
        }
    }

    pub fn print_diagnostics(&self, name: &str, source: &str) {
        let src = Arc::new(NamedSource::new(name, source.to_string()));
        for error in &self.errors {
            eprintln!(
                "{:?}",
                error.to_report_with_source(Arc::clone(&src), source)
            );
        }
    }

    /// Returns a cloned AST with all local variables and parameters renamed to unique hygienic IDs.
    ///
    /// Callers should ensure [`Self::errors`] is empty first (or use [`Self::try_alpha_rename`]).
    pub fn alpha_rename(&self, program: &Program) -> Program {
        let mut renamer = AlphaRenamer::new(self, program);
        program
            .iter()
            .map(|decl| renamer.rename_decl(decl))
            .collect()
    }

    /// Runs [`Self::alpha_rename`] only if semantic analysis produced no errors.
    pub fn try_alpha_rename(&self, program: &Program) -> Result<Program, &[SemanticError]> {
        if !self.errors.is_empty() {
            return Err(&self.errors);
        }
        Ok(self.alpha_rename(program))
    }
}

struct AlphaRenamer {
    scopes: Vec<HashMap<String, String>>,
    reserved: HashSet<String>,
    next_id: u32,
}

impl AlphaRenamer {
    fn new(analyzer: &Analyzer, program: &Program) -> Self {
        let mut reserved: HashSet<String> = analyzer.builtins.iter().cloned().collect();
        reserved.extend(analyzer.functions.keys().cloned());
        reserved.extend(analyzer.classes.keys().cloned());
        reserved.extend(analyzer.archetypes.keys().cloned());
        for decl in program {
            match &decl.kind {
                DeclKind::Function(f) => {
                    reserved.insert(f.name.clone());
                }
                DeclKind::Class(c) => {
                    reserved.insert(c.name.clone());
                }
                DeclKind::Archetype(a) => {
                    reserved.insert(a.name.clone());
                }
                DeclKind::TypeAlias { name, .. } => {
                    reserved.insert(name.clone());
                }
                DeclKind::Impl(_) => {}
            }
        }
        Self {
            scopes: vec![HashMap::new()],
            reserved,
            next_id: 0,
        }
    }

    fn enter_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn exit_scope(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
        }
    }

    fn fresh_name(&mut self, original: &str) -> String {
        loop {
            let candidate = format!("{}_{}", original, self.next_id);
            self.next_id += 1;
            if self.reserved.insert(candidate.clone()) {
                if let Some(frame) = self.scopes.last_mut() {
                    frame.insert(original.to_string(), candidate.clone());
                }
                return candidate;
            }
        }
    }

    fn lookup(&self, name: &str) -> Option<&str> {
        self.scopes
            .iter()
            .rev()
            .find_map(|frame| frame.get(name).map(String::as_str))
    }

    fn rename_decl(&mut self, decl: &DeclNode) -> DeclNode {
        let kind = match &decl.kind {
            DeclKind::Function(func) => DeclKind::Function(self.rename_function(func)),
            DeclKind::Impl(impl_decl) => DeclKind::Impl(ImplDecl {
                target: impl_decl.target.clone(),
                archetype: impl_decl.archetype.clone(),
                methods: impl_decl
                    .methods
                    .iter()
                    .map(|m| Node::new(self.rename_function(&m.kind), m.pos))
                    .collect(),
            }),
            DeclKind::Archetype(archetype) => DeclKind::Archetype(ArchetypeDecl {
                name: archetype.name.clone(),
                methods: archetype
                    .methods
                    .iter()
                    .map(|m| Node::new(self.rename_function(&m.kind), m.pos))
                    .collect(),
            }),
            other => other.clone(),
        };
        Node::new(kind, decl.pos)
    }

    fn rename_function(&mut self, func: &FunctionDecl) -> FunctionDecl {
        self.enter_scope();
        let params = func
            .params
            .iter()
            .map(|p| crate::frontend::parser::ast::Param {
                ty: p.ty.clone(),
                name: self.fresh_name(&p.name),
            })
            .collect();
        let body = func.body.as_ref().map(|b| self.rename_stmt(b));
        self.exit_scope();
        FunctionDecl {
            name: func.name.clone(),
            return_type: func.return_type.clone(),
            params,
            body,
        }
    }

    fn rename_stmt(&mut self, stmt: &StmtNode) -> StmtNode {
        let kind = match &stmt.kind {
            StmtKind::Empty | StmtKind::Break | StmtKind::Continue => stmt.kind.clone(),
            StmtKind::TypeAlias { .. } => stmt.kind.clone(),
            StmtKind::Return(expr) => StmtKind::Return(expr.as_ref().map(|e| self.rename_expr(e))),
            StmtKind::VarDecl { ty, name, init } => {
                // Rename initializer before introducing the new variable in scope.
                let new_init = init.as_ref().map(|e| self.rename_expr(e));
                let new_name = self.fresh_name(name);
                StmtKind::VarDecl {
                    ty: ty.clone(),
                    name: new_name,
                    init: new_init,
                }
            }
            StmtKind::VarDecls { ty, decls } => StmtKind::VarDecls {
                ty: ty.clone(),
                decls: decls
                    .iter()
                    .map(|d| {
                        let new_init = d.init.as_ref().map(|e| self.rename_expr(e));
                        let new_name = self.fresh_name(&d.name);
                        crate::frontend::parser::ast::VarDeclarator {
                            name: new_name,
                            init: new_init,
                        }
                    })
                    .collect(),
            },
            StmtKind::Expr(expr) => StmtKind::Expr(self.rename_expr(expr)),
            StmtKind::Block(stmts) => {
                self.enter_scope();
                let renamed = stmts.iter().map(|s| self.rename_stmt(s)).collect();
                self.exit_scope();
                StmtKind::Block(renamed)
            }
            StmtKind::If {
                condition,
                then_branch,
                else_branch,
            } => StmtKind::If {
                condition: self.rename_expr(condition),
                then_branch: Box::new(self.rename_stmt(then_branch)),
                else_branch: else_branch.as_ref().map(|b| Box::new(self.rename_stmt(b))),
            },
            StmtKind::While { condition, body } => StmtKind::While {
                condition: self.rename_expr(condition),
                body: Box::new(self.rename_stmt(body)),
            },
            StmtKind::DoWhile { body, condition } => StmtKind::DoWhile {
                body: Box::new(self.rename_stmt(body)),
                condition: self.rename_expr(condition),
            },
            StmtKind::For {
                init,
                condition,
                update,
                body,
            } => {
                self.enter_scope();
                let new_init = init.as_ref().map(|s| Box::new(self.rename_stmt(s)));
                let new_cond = condition.as_ref().map(|e| self.rename_expr(e));
                let new_upd = update.as_ref().map(|e| self.rename_expr(e));
                let new_body = Box::new(self.rename_stmt(body));
                self.exit_scope();
                StmtKind::For {
                    init: new_init,
                    condition: new_cond,
                    update: new_upd,
                    body: new_body,
                }
            }
        };
        Node::new(kind, stmt.pos)
    }

    fn rename_expr(&mut self, expr: &ExprNode) -> ExprNode {
        let kind = match &expr.kind {
            ExprKind::Variable(name) => {
                let renamed = self
                    .lookup(name)
                    .map(str::to_string)
                    .unwrap_or_else(|| name.clone());
                ExprKind::Variable(renamed)
            }
            ExprKind::Call { callee, args } => ExprKind::Call {
                callee: Box::new(self.rename_expr(callee)),
                args: args.iter().map(|a| self.rename_expr(a)).collect(),
            },
            ExprKind::Field { object, name } => ExprKind::Field {
                object: Box::new(self.rename_expr(object)),
                name: name.clone(),
            },
            ExprKind::New { class, args } => ExprKind::New {
                class: class.clone(),
                args: args.iter().map(|a| self.rename_expr(a)).collect(),
            },
            ExprKind::DynamicCast(inner) => {
                ExprKind::DynamicCast(Box::new(self.rename_expr(inner)))
            }
            ExprKind::Deref(inner) => ExprKind::Deref(Box::new(self.rename_expr(inner))),
            ExprKind::AddressOf(inner) => ExprKind::AddressOf(Box::new(self.rename_expr(inner))),
            ExprKind::Index { array, index } => ExprKind::Index {
                array: Box::new(self.rename_expr(array)),
                index: Box::new(self.rename_expr(index)),
            },
            ExprKind::ArrayLit(elems) => {
                ExprKind::ArrayLit(elems.iter().map(|e| self.rename_expr(e)).collect())
            }
            ExprKind::Assign { target, value } => ExprKind::Assign {
                target: Box::new(self.rename_expr(target)),
                value: Box::new(self.rename_expr(value)),
            },
            ExprKind::CompoundAssign { op, target, value } => ExprKind::CompoundAssign {
                op: *op,
                target: Box::new(self.rename_expr(target)),
                value: Box::new(self.rename_expr(value)),
            },
            ExprKind::PrefixUpdate { op, expr: inner } => ExprKind::PrefixUpdate {
                op: *op,
                expr: Box::new(self.rename_expr(inner)),
            },
            ExprKind::PostfixUpdate { op, expr: inner } => ExprKind::PostfixUpdate {
                op: *op,
                expr: Box::new(self.rename_expr(inner)),
            },
            ExprKind::Binary { op, left, right } => ExprKind::Binary {
                op: *op,
                left: Box::new(self.rename_expr(left)),
                right: Box::new(self.rename_expr(right)),
            },
            ExprKind::Unary { op, expr: inner } => ExprKind::Unary {
                op: *op,
                expr: Box::new(self.rename_expr(inner)),
            },
            other => other.clone(),
        };
        Node::new(kind, expr.pos)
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

    fn analyze_source(source: &str) -> Vec<SemanticError> {
        let program = crate::frontend::parser::parse("test", source).unwrap();
        let mut analyzer = Analyzer::new();
        analyzer.analyze(&program);
        analyzer.errors().to_vec()
    }

    #[test]
    fn typechecks_var_init_and_void_variables() {
        let errs = analyze_source(
            r#"
            fn void main() {
                int x = "hello";
                void y;
                int a = 1, b = true;
            }
            "#,
        );
        assert_eq!(errs.len(), 3, "{errs:?}");
        assert!(
            errs[0]
                .message
                .contains("Type mismatch in initialization of 'x'")
        );
        assert!(errs[1].message.contains("cannot have type 'void'"));
        assert!(
            errs[2]
                .message
                .contains("Type mismatch in initialization of 'b'")
        );
    }

    #[test]
    fn typechecks_return_statements() {
        let errs = analyze_source(
            r#"
            fn int f1() { return "bad"; }
            fn int f2() { return; }
            fn void f3() { return 1; }
            fn void f4() { return; }
            alias Num = int;
            fn Num f5() { return 42; }
            "#,
        );
        assert_eq!(errs.len(), 3, "{errs:?}");
        assert!(errs[0].message.contains("Return type mismatch"));
        assert!(
            errs[1]
                .message
                .contains("Expected return value of type 'int', found 'void'")
        );
        assert!(
            errs[2]
                .message
                .contains("Cannot return a value from a 'void' function")
        );
    }

    #[test]
    fn typechecks_conditions_and_loop_control() {
        let errs = analyze_source(
            r#"
            fn void main() {
                if (1) {}
                while ("no") {}
                do {} while (42);
                for (int i = 0; i; i++) {}
                break;
                continue;
                while (true) {
                    if (true) { break; }
                    continue;
                }
            }
            "#,
        );
        assert_eq!(errs.len(), 6, "{errs:?}");
        assert!(errs[0].message.contains("Condition must be 'bool'"));
        assert!(errs[1].message.contains("Condition must be 'bool'"));
        assert!(errs[2].message.contains("Condition must be 'bool'"));
        assert!(errs[3].message.contains("Condition must be 'bool'"));
        assert!(
            errs[4]
                .message
                .contains("'break' can only be used inside a loop")
        );
        assert!(
            errs[5]
                .message
                .contains("'continue' can only be used inside a loop")
        );
    }

    #[test]
    fn typechecks_binary_unary_and_update_operators() {
        let errs = analyze_source(
            r#"
            fn void main() {
                int a = 1 + "x";
                string s = "a" + "b";
                bool c1 = 1 < "x";
                bool c2 = 1 == "x";
                bool n = !42;
                int neg = -"hi";
                bool flag = true;
                flag++;
                int x = 1;
                x += "bad";
                int ok = +x + -1;
            }
            "#,
        );
        assert_eq!(errs.len(), 7, "{errs:?}");
        assert!(errs[0].message.contains("Operator '+' cannot be applied"));
        assert!(
            errs[1]
                .message
                .contains("Comparison operator cannot be applied")
        );
        assert!(
            errs[2]
                .message
                .contains("Cannot compare 'int' and 'string'")
        );
        assert!(errs[3].message.contains("Logical '!' requires 'bool'"));
        assert!(errs[4].message.contains("Unary operator cannot be applied"));
        assert!(
            errs[5]
                .message
                .contains("Cannot apply increment/decrement to type 'bool'")
        );
        assert!(
            errs[6]
                .message
                .contains("Compound assignment cannot be applied")
        );
    }

    #[test]
    fn typechecks_function_calls_and_builtins() {
        let errs = analyze_source(
            r#"
            fn void noop() {}
            fn int add(int a, int b) { return a + b; }
            fn void main() {
                int r1 = add(1);
                int r2 = add(1, "two");
                int x = 10;
                x();
                writeln(noop());
                int ok = add(1, 2);
            }
            "#,
        );
        assert_eq!(errs.len(), 4, "{errs:?}");
        assert!(errs[0].message.contains("expects 2 argument(s), got 1"));
        assert!(errs[1].message.contains("Argument 2 type mismatch"));
        assert!(errs[2].message.contains("is not callable"));
        assert!(errs[3].message.contains("Cannot pass 'void' expression"));
    }

    #[test]
    fn typechecks_arrays_and_indexing() {
        let errs = analyze_source(
            r#"
            fn void main() {
                int[] a = [1, "bad"];
                int[2] b = [1, 2, 3];
                int[] empty = [];
                int[] ok = [1, 2, 3];
                int v = ok["idx"];
                int z = 5[0];
            }
            "#,
        );
        assert_eq!(errs.len(), 4, "{errs:?}");
        assert!(
            errs[0]
                .message
                .contains("Array literal element type mismatch")
        );
        assert!(
            errs[1]
                .message
                .contains("Type mismatch in initialization of 'b'")
        );
        assert!(errs[2].message.contains("Array index must be 'int'"));
        assert!(
            errs[3]
                .message
                .contains("Cannot index into non-array type 'int'")
        );
    }

    #[test]
    fn typechecks_pointers_deref_and_address_of() {
        let errs = analyze_source(
            r#"
            fn void main() {
                int x = 10;
                int *p = &x;
                int y = *p;
                int bad1 = *x;
                *p = "bad";
                string *bad3 = p;
            }
            "#,
        );
        assert_eq!(errs.len(), 3, "{errs:?}");
        assert!(
            errs[0]
                .message
                .contains("Cannot dereference non-pointer type 'int'")
        );
        assert!(errs[1].message.contains("Cannot assign 'string' to 'int'"));
        assert!(
            errs[2]
                .message
                .contains("Type mismatch in initialization of 'bad3'")
        );
    }

    #[test]
    fn typechecks_classes_archetypes_self_new_and_dynamic_cast() {
        let ok_errs = analyze_source(
            r#"
            archetype Animal {
                fn void breathe();
                fn void move();
            }
            class Dog {
                string name;
            }
            impl Dog {
                fn string get_name() {
                    return self.name;
                }
            }
            impl Animal for Dog {
                fn void breathe() { writeln("breathe"); }
                fn void move() { writeln("move"); }
            }
            class Puppy extends Dog {}
            fn void main() {
                Animal *a = new Dog("Samo");
                a.move();
                Dog *d = dynamic_cast(a);
                string n = d.get_name();
                Puppy p = new Puppy("Tiny");
                Animal *a2 = new Puppy("Tiny");
            }
            "#,
        );
        assert!(ok_errs.is_empty(), "{ok_errs:?}");

        let bad_errs = analyze_source(
            r#"
            class Dog { string name; }
            impl Dog {
                fn int bad_ret() { return self.name; }
                fn void missing_member() { int x = self.age; }
            }
            fn void main() {
                int s = self;
                Dog d = new Dog(123);
                Dog *bad_cast = dynamic_cast(42);
                d.unknown();
            }
            "#,
        );
        assert_eq!(bad_errs.len(), 6, "{bad_errs:?}");
        assert!(bad_errs[0].message.contains("Return type mismatch"));
        assert!(
            bad_errs[1]
                .message
                .contains("no field or method named 'age'")
        );
        assert!(
            bad_errs[2]
                .message
                .contains("'self' can only be used inside an impl block")
        );
        assert!(
            bad_errs[3]
                .message
                .contains("Constructor argument 1 for 'Dog' type mismatch")
        );
        assert!(
            bad_errs[4]
                .message
                .contains("'dynamic_cast' requires a class or archetype pointer")
        );
        assert!(
            bad_errs[5]
                .message
                .contains("no field or method named 'unknown'")
        );
    }

    #[test]
    fn alpha_renames_shadowed_variables_and_preserves_functions() {
        let mut analyzer = Analyzer::new();
        let program = crate::frontend::parser::parse(
            "test",
            r#"
            fn int helper(int x) {
                return x + 1;
            }
            fn int main() {
                int x = 10;
                {
                    int x = 20;
                    writeln(x);
                }
                return helper(x);
            }
            "#,
        )
        .unwrap();

        analyzer.analyze(&program);
        assert!(analyzer.errors().is_empty(), "{:?}", analyzer.errors());

        let renamed = analyzer.alpha_rename(&program);
        let DeclKind::Function(main_fn) = &renamed[1].kind else {
            panic!("expected main function");
        };
        let Some(StmtKind::Block(stmts)) = main_fn.body.as_ref().map(|b| &b.kind) else {
            panic!("expected block body");
        };
        let StmtKind::VarDecl {
            name: outer_name, ..
        } = &stmts[0].kind
        else {
            panic!("expected outer var decl");
        };
        let StmtKind::Block(inner_stmts) = &stmts[1].kind else {
            panic!("expected inner block");
        };
        let StmtKind::VarDecl {
            name: inner_name, ..
        } = &inner_stmts[0].kind
        else {
            panic!("expected inner var decl");
        };
        assert_ne!(outer_name, "x");
        assert_ne!(inner_name, "x");
        assert_ne!(outer_name, inner_name);

        let StmtKind::Return(Some(ret_expr)) = &stmts[2].kind else {
            panic!("expected return");
        };
        let ExprKind::Call { callee, args } = &ret_expr.kind else {
            panic!("expected call");
        };
        assert!(matches!(&callee.kind, ExprKind::Variable(n) if n == "helper"));
        assert!(matches!(&args[0].kind, ExprKind::Variable(n) if n == outer_name));
    }

    #[test]
    fn alpha_renames_lr_parsed_programs_and_avoids_top_level_collisions() {
        let source = r#"
            fn int x_0() { return 1; }
            fn int main() {
                int x = 5;
                int y = 6;
                {
                    int x = x + y;
                    writeln(x);
                }
                return x + x_0();
            }
        "#;
        let lr_program = crate::frontend::lr_parser::parse("test", source).unwrap();
        let mut analyzer = Analyzer::new();
        analyzer.analyze(&lr_program);
        assert!(analyzer.errors().is_empty(), "{:?}", analyzer.errors());

        let renamed = analyzer.try_alpha_rename(&lr_program).unwrap();
        let mut reanalyzer = Analyzer::new();
        reanalyzer.analyze(&renamed);
        assert!(reanalyzer.errors().is_empty(), "{:?}", reanalyzer.errors());

        let DeclKind::Function(main_fn) = &renamed[1].kind else {
            panic!("expected main");
        };
        let Some(StmtKind::Block(stmts)) = main_fn.body.as_ref().map(|b| &b.kind) else {
            panic!("expected block");
        };
        let StmtKind::VarDecl { name: outer_x, .. } = &stmts[0].kind else {
            panic!("expected var decl");
        };
        assert_ne!(outer_x, "x_0");
    }
}
