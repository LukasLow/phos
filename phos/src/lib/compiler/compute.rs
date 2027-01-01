//! Built-in core:compute. Its Phos contracts supply both the compiler and offline tools.
use crate::{
    ast::{Item, ModulePath, Program},
    codegen::ModuleApi,
    lexer, parser,
    types::ModuleTypeInfo,
};
use std::sync::LazyLock;

pub const NAME: &str = "core:compute";
pub const SOURCE: &str = include_str!("compute.phos");

pub(crate) fn matches(path: &ModulePath) -> bool {
    path.is_bare() && path.segments == ["core", "compute"]
}

pub static DECLARATIONS: LazyLock<Program> = LazyLock::new(|| {
    lexer::lex(SOURCE, NAME)
        .and_then(|tokens| parser::parse(tokens, NAME))
        .unwrap_or_else(|e| panic!("{}", e.render(SOURCE)))
});

pub(crate) static API: LazyLock<ModuleApi> = LazyLock::new(|| {
    let mut program = Program::default();
    let mut types = ModuleTypeInfo {
        mod_name: NAME.into(),
        ..Default::default()
    };
    for contract in &DECLARATIONS.apis {
        let function = parser::builtin_signature(&contract.signature, NAME)
            .expect("invalid core:compute signature");
        let params = function
            .params
            .iter()
            .map(|p| (p.name.clone(), p.ty.clone()))
            .collect();
        let ret = function.ret.as_ref().map(|r| r.ty.clone());
        types.fn_sigs.insert(function.name.clone(), (params, ret));
        program.items.push(Item::Fn(function));
    }
    ModuleApi::from_program_with_deps(&program, &Default::default(), &types, &Default::default())
});
