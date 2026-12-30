use super::*;

impl Driver {
    pub fn emit_rust(&self, target: &Path, prod: bool) -> Result<String, CompileError> {
        self.emit_rust_with_context(
            target,
            &BuildContext::for_host(if prod { "prod" } else { "dev" }),
        )
    }

    pub fn emit_rust_with_context(
        &self,
        target: &Path,
        ctx: &BuildContext,
    ) -> Result<String, CompileError> {
        if ctx.lto.is_some() {
            return Err(CompileError::Frontend(
                "--lto ist für emit nicht verfügbar.\n".into(),
            ));
        }
        let (_manifest, mut modules) =
            self.load_module_graph(target, ctx, false, self.file_target)?;
        let mut cache = Session::start(&self.cache_dir, false)?;
        let std = self.load_required_std(&modules, ctx, &mut cache)?;
        let all_apis = build_all_apis(&mut modules, &std)?;
        if ctx.profile == "prod" {
            let (rs, _, _) = build_prod_bundle(&modules, &all_apis, false, "<prod-bundle>")?;
            Ok(rs)
        } else {
            let entry = modules.last().unwrap();
            let cg = generate_with_context(
                &entry.name,
                &entry.program,
                (&entry.hl_display, &entry.hl_source),
                "<emitted>",
                &entry.resolved_imports,
                &all_apis,
                EmitKind::Crate { is_lib: false },
            )
            .map_err(CompileError::Frontend)?;
            Ok(cg.rust_source)
        }
    }
}
