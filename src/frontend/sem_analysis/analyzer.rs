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
    decl_resolutions: HashMap<(Location, String), SymbolId>,
    renameable_symbols: HashSet<SymbolId>,
    next_symbol_id: u32,
    errors: Vec<SemanticError>,
    classes: HashMap<String, ClassInfo>,
    archetypes: HashMap<String, ArchetypeInfo>,
    archetype_impls: HashMap<String, HashSet<String>>,
    functions: HashMap<String, FunctionSig>,
    type_aliases: Vec<HashMap<String, Type>>,
    builtins: HashSet<String>,
    loop_depth: usize,
    current_impl_target: Option<String>,
    current_return_type: Option<Type>,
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
            archetype_impls: HashMap::new(),
            functions: HashMap::new(),
            type_aliases: vec![HashMap::new()],
            builtins: HashSet::new(),
            loop_depth: 0,
            current_impl_target: None,
            current_return_type: None,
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

    fn validate_value_type(&mut self, ty: &Type, position: Location) {
        self.validate_type(ty, position);
        match self.resolve_type(ty) {
            Type::Void => {
                self.push_error(
                    "Type 'void' cannot be used for variables, parameters, or fields.",
                    position,
                );
            }
            Type::Array(inner, _) if self.resolve_type(&inner) == Type::Void => {
                self.push_error("Array element type cannot be 'void'.", position);
            }
            _ => {}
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
            self.validate_value_type(&field.ty, position);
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
                self.validate_value_type(&param.ty, method_node.pos);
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
            let mut conforms = true;
            for (req_name, req_sig) in &arch_info.methods {
                match impl_methods.get(req_name) {
                    None => {
                        conforms = false;
                        self.push_error(
                            format!(
                                "Class '{}' is missing method '{}' required by archetype '{}'.",
                                impl_decl.target, req_name, arch_name
                            ),
                            position,
                        );
                    }
                    Some(found_sig) if found_sig.params.len() != req_sig.params.len() => {
                        conforms = false;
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
                                conforms = false;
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
                            conforms = false;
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
            if conforms {
                self.archetype_impls
                    .entry(target_name)
                    .or_default()
                    .insert(arch_name.clone());
            }
        }
    }

    /// Creates a function scope and registers its parameters.
    fn analyze_function(&mut self, function: &FunctionDecl, function_position: Location) {
        self.validate_type(&function.return_type, function_position);
        let prev_return = self
            .current_return_type
            .replace(function.return_type.clone());
        self.enter_scope();

        for parameter in &function.params {
            self.validate_value_type(&parameter.ty, function_position);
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
            if self.resolve_type(&function.return_type) != Type::Void
                && !Self::stmt_always_returns(body)
            {
                self.push_error(
                    format!(
                        "Function '{}' may not return a value on all code paths.",
                        function.name
                    ),
                    function_position,
                );
            }
        }

        self.exit_scope();
        self.current_return_type = prev_return;
    }

    fn stmt_always_returns(stmt: &StmtNode) -> bool {
        match &stmt.kind {
            StmtKind::Return(_) => true,
            StmtKind::Block(stmts) => stmts.iter().any(Self::stmt_always_returns),
            StmtKind::If {
                then_branch,
                else_branch: Some(else_branch),
                ..
            } => Self::stmt_always_returns(then_branch) && Self::stmt_always_returns(else_branch),
            _ => false,
        }
    }

    /// Resolves a value identifier against the current scope and its parents.
    fn resolve_name(&mut self, name: &str, position: Location) -> Option<Type> {
        match self.scopes.lookup(name) {
            Some(info) => {
                self.resolutions.insert(position, info.id);
                if info.kind != Symbol::Variable {
                    self.push_error(format!("'{}' is not a value.", name), position);
                    return None;
                }
                Some(info.data_type)
            }
            None => {
                self.push_error(format!("Undefined identifier '{}'.", name), position);
                None
            }
        }
    }

    fn is_subtype_or_impl(&self, sub: &str, sup: &str) -> bool {
        if sub == sup {
            return true;
        }
        let mut visited = HashSet::new();
        let mut current = Some(sub.to_string());
        while let Some(name) = current {
            if !visited.insert(name.clone()) {
                break;
            }
            if name == sup {
                return true;
            }
            if self
                .archetype_impls
                .get(&name)
                .is_some_and(|impls| impls.contains(sup))
            {
                return true;
            }
            current = self.classes.get(&name).and_then(|c| c.extends.clone());
        }
        false
    }

    fn is_assignable(&self, expected: &Type, actual: &Type) -> bool {
        let exp = self.resolve_type(expected);
        let act = self.resolve_type(actual);
        if exp == act {
            return true;
        }
        match (&exp, &act) {
            (Type::Array(e_inner, None), Type::Array(a_inner, _)) => {
                self.resolve_type(e_inner) == self.resolve_type(a_inner)
            }
            (Type::Named(sup), Type::Named(sub)) => self.is_subtype_or_impl(sub, sup),
            (Type::Pointer(e_inner), Type::Pointer(a_inner)) => {
                self.resolve_type(e_inner) == self.resolve_type(a_inner)
            }
            (Type::Pointer(e_inner), Type::Named(sub)) => match e_inner.as_ref() {
                Type::Named(sup) => self.is_subtype_or_impl(sub, sup),
                _ => false,
            },
            _ => false,
        }
    }

    fn is_numeric(&self, ty: &Type) -> bool {
        matches!(self.resolve_type(ty), Type::Int | Type::Float)
    }

    fn lookup_class_field(&self, class_name: &str, field_name: &str) -> Option<Type> {
        let mut visited = HashSet::new();
        let mut current = Some(class_name.to_string());
        while let Some(name) = current {
            if !visited.insert(name.clone()) {
                break;
            }
            if let Some(info) = self.classes.get(&name) {
                if let Some(ty) = info.fields.get(field_name) {
                    return Some(ty.clone());
                }
                current = info.extends.clone();
            } else {
                break;
            }
        }
        None
    }

    fn lookup_method_sig(&self, type_name: &str, method_name: &str) -> Option<FunctionSig> {
        if let Some(arch) = self.archetypes.get(type_name)
            && let Some(sig) = arch.methods.get(method_name)
        {
            return Some(sig.clone());
        }
        let mut visited = HashSet::new();
        let mut current = Some(type_name.to_string());
        while let Some(name) = current {
            if !visited.insert(name.clone()) {
                break;
            }
            if let Some(info) = self.classes.get(&name) {
                if let Some(sig) = info.methods.get(method_name) {
                    return Some(sig.clone());
                }
                current = info.extends.clone();
            } else {
                break;
            }
        }
        None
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
                let expected = self.current_return_type.clone();
                match (expr, expected) {
                    (None, Some(exp)) if self.resolve_type(&exp) != Type::Void => {
                        self.push_error(
                            format!("Missing return value for function returning {:?}.", exp),
                            statement.pos,
                        );
                    }
                    (Some(expr), Some(exp)) => {
                        let actual = self.analyze_expr_with_expected(expr, Some(&exp));
                        if self.resolve_type(&exp) == Type::Void {
                            self.push_error(
                                "Cannot return a value from a void function.",
                                statement.pos,
                            );
                        } else if let Some(act) = actual
                            && !self.is_assignable(&exp, &act)
                        {
                            self.push_error(
                                format!(
                                    "Return type mismatch: expected {:?}, found {:?}.",
                                    exp, act
                                ),
                                statement.pos,
                            );
                        }
                    }
                    (Some(expr), None) => {
                        self.analyze_expr(expr);
                    }
                    (None, _) => {}
                }
            }

            StmtKind::VarDecl { ty, name, init } => {
                self.validate_value_type(ty, statement.pos);
                // Analyze the initializer before introducing the new name.
                if let Some(expr) = init
                    && let Some(actual) = self.analyze_expr_with_expected(expr, Some(ty))
                    && !self.is_assignable(ty, &actual)
                {
                    self.push_error(
                        format!(
                            "Type mismatch in declaration of '{}': expected {:?}, found {:?}.",
                            name, ty, actual
                        ),
                        statement.pos,
                    );
                }

                if !self.declare_symbol(name.clone(), Symbol::Variable, ty.clone(), statement.pos) {
                    self.push_error(
                        format!("Variable '{}' is already declared in this scope.", name),
                        statement.pos,
                    );
                }
            }

            StmtKind::VarDecls { ty, decls } => {
                self.validate_value_type(ty, statement.pos);
                for declaration in decls {
                    if let Some(expr) = &declaration.init
                        && let Some(actual) = self.analyze_expr_with_expected(expr, Some(ty))
                        && !self.is_assignable(ty, &actual)
                    {
                        self.push_error(
                            format!(
                                "Type mismatch in declaration of '{}': expected {:?}, found {:?}.",
                                declaration.name, ty, actual
                            ),
                            statement.pos,
                        );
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

    fn check_condition(&mut self, condition: &ExprNode) {
        if let Some(cond_ty) = self.analyze_expr(condition)
            && self.resolve_type(&cond_ty) != Type::Bool
        {
            self.push_error(
                format!("Condition must have type Bool, found {:?}.", cond_ty),
                condition.pos,
            );
        }
    }

    /// Traverses expressions, resolves references, and checks types.
    fn analyze_expr(&mut self, expression: &ExprNode) -> Option<Type> {
        self.analyze_expr_with_expected(expression, None)
    }

    fn analyze_expr_with_expected(
        &mut self,
        expression: &ExprNode,
        expected: Option<&Type>,
    ) -> Option<Type> {
        match &expression.kind {
            ExprKind::Variable(name) => self.resolve_name(name, expression.pos),

            ExprKind::Call { callee, args } => self.analyze_call(callee, args, expression.pos),

            ExprKind::Field { object, name } => {
                let obj_ty = self.analyze_expr(object)?;
                let base_ty = match self.resolve_type(&obj_ty) {
                    Type::Pointer(inner) => self.resolve_type(&inner),
                    other => other,
                };
                if let Type::Named(type_name) = base_ty {
                    if let Some(field_ty) = self.lookup_class_field(&type_name, name) {
                        return Some(field_ty);
                    }
                    if self.lookup_method_sig(&type_name, name).is_some() {
                        self.push_error(
                            format!("Method '{}' on '{}' must be called.", name, type_name),
                            expression.pos,
                        );
                        return None;
                    }
                    self.push_error(
                        format!("Unknown field '{}' on type '{}'.", name, type_name),
                        expression.pos,
                    );
                } else {
                    self.push_error(
                        format!(
                            "Cannot access field '{}' on non-class type {:?}.",
                            name, obj_ty
                        ),
                        expression.pos,
                    );
                }
                None
            }

            ExprKind::New { class, args } => {
                let resolved_class = self.resolve_class_name(class);
                if !self.classes.contains_key(&resolved_class) {
                    self.push_error(
                        format!("Cannot instantiate undefined class '{}'.", class),
                        expression.pos,
                    );
                    for arg in args {
                        self.analyze_expr(arg);
                    }
                    return None;
                }
                for arg in args {
                    self.analyze_expr(arg);
                }
                Some(Type::Named(resolved_class))
            }

            ExprKind::DynamicCast(expr) => {
                self.analyze_expr(expr);
                if let Some(exp) = expected {
                    Some(exp.clone())
                } else {
                    self.push_error(
                        "Cannot infer target type of 'dynamic_cast' without type context.",
                        expression.pos,
                    );
                    None
                }
            }

            ExprKind::Deref(expr) => {
                let inner_ty = self.analyze_expr(expr)?;
                match self.resolve_type(&inner_ty) {
                    Type::Pointer(target) => Some(*target),
                    other => {
                        self.push_error(
                            format!("Cannot dereference non-pointer type {:?}.", other),
                            expression.pos,
                        );
                        None
                    }
                }
            }

            ExprKind::AddressOf(expr) => {
                self.validate_lvalue(expr, "take address of");
                let inner_ty = self.analyze_expr(expr)?;
                Some(Type::Pointer(Box::new(inner_ty)))
            }

            ExprKind::Index { array, index } => {
                let arr_ty = self.analyze_expr(array);
                if let Some(idx_ty) = self.analyze_expr(index)
                    && self.resolve_type(&idx_ty) != Type::Int
                {
                    self.push_error(
                        format!("Array index must have type Int, found {:?}.", idx_ty),
                        index.pos,
                    );
                }
                match arr_ty.map(|t| self.resolve_type(&t)) {
                    Some(Type::Array(inner, _)) => Some(*inner),
                    Some(other) => {
                        self.push_error(
                            format!("Cannot index non-array type {:?}.", other),
                            expression.pos,
                        );
                        None
                    }
                    None => None,
                }
            }

            ExprKind::ArrayLit(elements) => {
                let expected_elem = expected.and_then(|ty| match self.resolve_type(ty) {
                    Type::Array(inner, _) => Some(*inner),
                    _ => None,
                });
                if elements.is_empty() {
                    if let Some(elem_ty) = expected_elem {
                        return Some(Type::Array(Box::new(elem_ty), Some(0)));
                    }
                    self.push_error(
                        "Cannot infer element type of empty array literal.",
                        expression.pos,
                    );
                    return None;
                }
                let mut elem_ty: Option<Type> = expected_elem;
                for element in elements {
                    if let Some(ty) = self.analyze_expr_with_expected(element, elem_ty.as_ref()) {
                        if let Some(expected_el) = &elem_ty {
                            if !self.is_assignable(expected_el, &ty) {
                                self.push_error(
                                    format!(
                                        "Array literal element type mismatch: expected {:?}, found {:?}.",
                                        expected_el, ty
                                    ),
                                    element.pos,
                                );
                            }
                        } else {
                            elem_ty = Some(ty);
                        }
                    }
                }
                elem_ty.map(|t| Type::Array(Box::new(t), Some(elements.len())))
            }

            ExprKind::Assign { target, value } => {
                self.validate_lvalue(target, "assign to");
                let target_ty = self.analyze_expr(target);
                let value_ty = self.analyze_expr_with_expected(value, target_ty.as_ref());
                if let (Some(t_ty), Some(v_ty)) = (&target_ty, &value_ty)
                    && !self.is_assignable(t_ty, v_ty)
                {
                    self.push_error(
                        format!(
                            "Assignment type mismatch: cannot assign {:?} to {:?}.",
                            v_ty, t_ty
                        ),
                        expression.pos,
                    );
                }
                target_ty
            }

            ExprKind::CompoundAssign { op, target, value } => {
                self.validate_lvalue(target, "assign to");
                let target_ty = self.analyze_expr(target);
                let value_ty = self.analyze_expr(value);
                if let (Some(t_ty), Some(v_ty)) = (&target_ty, &value_ty) {
                    let t_res = self.resolve_type(t_ty);
                    let v_res = self.resolve_type(v_ty);
                    let valid = match op {
                        CompoundAssignOp::Add => {
                            (self.is_numeric(&t_res) && t_res == v_res)
                                || (t_res == Type::String && v_res == Type::String)
                        }
                        CompoundAssignOp::Sub | CompoundAssignOp::Mul | CompoundAssignOp::Div => {
                            self.is_numeric(&t_res) && t_res == v_res
                        }
                    };
                    if !valid {
                        self.push_error(
                            format!(
                                "Invalid compound assignment between {:?} and {:?}.",
                                t_ty, v_ty
                            ),
                            expression.pos,
                        );
                    }
                }
                target_ty
            }

            ExprKind::PrefixUpdate { expr, .. } | ExprKind::PostfixUpdate { expr, .. } => {
                self.validate_lvalue(expr, "modify");
                let ty = self.analyze_expr(expr);
                if let Some(t) = &ty
                    && !self.is_numeric(t)
                {
                    self.push_error(
                        format!("Increment/decrement requires numeric type, found {:?}.", t),
                        expression.pos,
                    );
                }
                ty
            }

            ExprKind::Unary { op, expr } => {
                let ty = self.analyze_expr(expr)?;
                let resolved = self.resolve_type(&ty);
                match op {
                    UnaryOp::Pos | UnaryOp::Neg => {
                        if !self.is_numeric(&resolved) {
                            self.push_error(
                                format!(
                                    "Unary numeric operator requires Int or Float, found {:?}.",
                                    resolved
                                ),
                                expression.pos,
                            );
                            None
                        } else {
                            Some(resolved)
                        }
                    }
                    UnaryOp::Not => {
                        if resolved != Type::Bool {
                            self.push_error(
                                format!("Logical '!' requires Bool, found {:?}.", resolved),
                                expression.pos,
                            );
                            None
                        } else {
                            Some(Type::Bool)
                        }
                    }
                }
            }

            ExprKind::Binary { op, left, right } => {
                let left_ty = self.analyze_expr(left);
                let right_ty = self.analyze_expr(right);
                let (Some(l_ty), Some(r_ty)) = (left_ty, right_ty) else {
                    return None;
                };
                let l_res = self.resolve_type(&l_ty);
                let r_res = self.resolve_type(&r_ty);
                match op {
                    BinaryOp::Add => {
                        if (self.is_numeric(&l_res) && l_res == r_res)
                            || (l_res == Type::String && r_res == Type::String)
                        {
                            Some(l_res)
                        } else {
                            self.push_error(
                                format!("Invalid operands for '+': {:?} and {:?}.", l_res, r_res),
                                expression.pos,
                            );
                            None
                        }
                    }
                    BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div => {
                        if self.is_numeric(&l_res) && l_res == r_res {
                            Some(l_res)
                        } else {
                            self.push_error(
                                format!(
                                    "Invalid arithmetic operands: {:?} and {:?}.",
                                    l_res, r_res
                                ),
                                expression.pos,
                            );
                            None
                        }
                    }
                    BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                        if self.is_numeric(&l_res) && l_res == r_res {
                            Some(Type::Bool)
                        } else {
                            self.push_error(
                                format!(
                                    "Invalid comparison operands: {:?} and {:?}.",
                                    l_res, r_res
                                ),
                                expression.pos,
                            );
                            None
                        }
                    }
                    BinaryOp::Eq | BinaryOp::Ne => {
                        if self.is_assignable(&l_res, &r_res) || self.is_assignable(&r_res, &l_res)
                        {
                            Some(Type::Bool)
                        } else {
                            self.push_error(
                                format!("Cannot compare {:?} and {:?}.", l_res, r_res),
                                expression.pos,
                            );
                            None
                        }
                    }
                }
            }

            ExprKind::SelfRef => {
                if let Some(target) = &self.current_impl_target {
                    Some(Type::Named(target.clone()))
                } else {
                    self.push_error(
                        "'self' can only be used inside an impl method.",
                        expression.pos,
                    );
                    None
                }
            }

            ExprKind::IntLit(_) => Some(Type::Int),
            ExprKind::FloatLit(_) => Some(Type::Float),
            ExprKind::StringLit(_) => Some(Type::String),
            ExprKind::BoolLit(_) => Some(Type::Bool),
        }
    }

    fn analyze_call(
        &mut self,
        callee: &ExprNode,
        args: &[ExprNode],
        position: Location,
    ) -> Option<Type> {
        let arg_types: Vec<Option<Type>> = args.iter().map(|a| self.analyze_expr(a)).collect();

        match &callee.kind {
            ExprKind::Variable(name) => {
                let Some(info) = self.scopes.lookup(name) else {
                    self.push_error(format!("Undefined identifier '{}'.", name), callee.pos);
                    return None;
                };
                self.resolutions.insert(callee.pos, info.id);
                if info.kind != Symbol::Function {
                    self.push_error(format!("'{}' is not callable.", name), callee.pos);
                    return None;
                }
                if self.builtins.contains(name) {
                    return Some(Type::Void);
                }
                if let Some(sig) = self.functions.get(name).cloned() {
                    self.check_call_args(name, &sig, &arg_types, position);
                    return Some(sig.return_type);
                }
                None
            }
            ExprKind::Field { object, name } => {
                let obj_ty = self.analyze_expr(object)?;
                let base_ty = match self.resolve_type(&obj_ty) {
                    Type::Pointer(inner) => self.resolve_type(&inner),
                    other => other,
                };
                if let Type::Named(type_name) = base_ty {
                    if let Some(sig) = self.lookup_method_sig(&type_name, name) {
                        self.check_call_args(name, &sig, &arg_types, position);
                        return Some(sig.return_type);
                    }
                    self.push_error(
                        format!("Unknown method '{}' on type '{}'.", name, type_name),
                        position,
                    );
                } else {
                    self.push_error(
                        format!(
                            "Cannot call method '{}' on non-class type {:?}.",
                            name, obj_ty
                        ),
                        position,
                    );
                }
                None
            }
            _ => {
                self.analyze_expr(callee);
                self.push_error("Expression is not callable.", callee.pos);
                None
            }
        }
    }

    fn check_call_args(
        &mut self,
        name: &str,
        sig: &FunctionSig,
        arg_types: &[Option<Type>],
        position: Location,
    ) {
        if arg_types.len() != sig.params.len() {
            self.push_error(
                format!(
                    "Function '{}' expects {} arguments, got {}.",
                    name,
                    sig.params.len(),
                    arg_types.len()
                ),
                position,
            );
            return;
        }
        for (idx, (expected, actual)) in sig.params.iter().zip(arg_types.iter()).enumerate() {
            if let Some(act) = actual
                && !self.is_assignable(expected, act)
            {
                self.push_error(
                    format!(
                        "Argument {} of '{}' expected {:?}, found {:?}.",
                        idx + 1,
                        name,
                        expected,
                        act
                    ),
                    position,
                );
            }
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

        let body = block(vec![Node::new(
            StmtKind::Return(Some(Node::new(
                ExprKind::Variable("age".to_string()),
                variable_pos,
            ))),
            variable_pos,
        )]);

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

        let main_body = block(vec![Node::new(StmtKind::Return(Some(call)), call_pos)]);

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

    #[test]
    fn rejects_type_mismatches_and_arity_errors() {
        let mut analyzer = Analyzer::new();
        let program = crate::frontend::parser::parse(
            "test",
            r#"
            fn int add(int a, int b) {
                return "wrong";
            }
            fn void main() {
                int x = "hello";
                if (42) {
                    x = true;
                }
                int y = add(1);
                int z = add(1, "two");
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
        assert!(msgs.iter().any(|m| m.contains("Return type mismatch")));
        assert!(
            msgs.iter()
                .any(|m| m.contains("Type mismatch in declaration of 'x'"))
        );
        assert!(
            msgs.iter()
                .any(|m| m.contains("Condition must have type Bool"))
        );
        assert!(msgs.iter().any(|m| m.contains("Assignment type mismatch")));
        assert!(
            msgs.iter()
                .any(|m| m.contains("expects 2 arguments, got 1"))
        );
        assert!(
            msgs.iter()
                .any(|m| m.contains("Argument 2 of 'add' expected Int"))
        );
    }

    #[test]
    fn type_checks_arrays_pointers_aliases_and_methods() {
        let mut analyzer = Analyzer::new();
        let program = crate::frontend::parser::parse(
            "test",
            r#"
            alias num = int;
            archetype Animal {
                fn void move();
            }
            class Dog {
                string name;
            }
            impl Animal for Dog {
                fn void move() {}
            }
            fn int sum_first(int[] arr) {
                return arr[0];
            }
            fn void main() {
                num a = 10;
                int *p = &a;
                int deref = *p;
                int[2] nums = [1, 2];
                int first = sum_first(nums);
                Animal *animal = new Dog();
                animal.move();
            }
            "#,
        )
        .unwrap();

        analyzer.analyze(&program);
        assert!(analyzer.errors().is_empty(), "{:?}", analyzer.errors());
    }

    #[test]
    fn rejects_non_value_identifiers_and_non_callable_calls() {
        let mut analyzer = Analyzer::new();
        let program = crate::frontend::parser::parse(
            "test",
            r#"
            class Dog { string name; }
            impl Dog { fn string get_name() { return self.name; } }
            fn int add(int a, int b) { return a + b; }
            fn void main() {
                string n = Dog.name;
                string m = Dog.get_name();
                Dog();
                int x = 1;
                x();
                string add = "x";
                int y = add(1, 2);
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
        assert!(msgs.iter().any(|m| m.contains("'Dog' is not a value")));
        assert!(msgs.iter().any(|m| m.contains("'Dog' is not callable")));
        assert!(msgs.iter().any(|m| m.contains("'x' is not callable")));
        assert!(msgs.iter().any(|m| m.contains("'add' is not callable")));
    }

    #[test]
    fn handles_contextual_array_literals_string_compound_assign_and_missing_returns() {
        let mut analyzer = Analyzer::new();
        let program = crate::frontend::parser::parse(
            "test",
            r#"
            class Animal {}
            class Puppy extends Animal {}
            fn int missing_ret(bool flag) {
                if (flag) {
                    return 1;
                }
            }
            fn void main() {
                Animal[] xs = [new Puppy(), new Animal()];
                string s = "a";
                s += "b";
                int bad = [];
                void v;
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
                .any(|m| m.contains("may not return a value on all code paths"))
        );
        assert!(
            msgs.iter()
                .any(|m| m.contains("Cannot infer element type of empty array literal"))
        );
        assert!(
            msgs.iter()
                .any(|m| m.contains("Type 'void' cannot be used"))
        );
        assert!(
            !msgs
                .iter()
                .any(|m| m.contains("Array literal element type mismatch"))
        );
        assert!(
            !msgs
                .iter()
                .any(|m| m.contains("Invalid compound assignment"))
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
