use crate::{
    analysis, layout, pagination, pdf, pipeline, resolver, script, EngineConfig, LayoutDocument,
    LayoutViewport, PaginatedDocument, PreparedDocument, RenderError, RenderPlan, RenderRequest,
    Result,
};

#[derive(Debug, Clone)]
pub struct Engine {
    config: EngineConfig,
}

impl Default for Engine {
    fn default() -> Self {
        Self {
            config: EngineConfig::default(),
        }
    }
}

impl Engine {
    pub fn new(config: EngineConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    pub fn inspect(&self, request: &RenderRequest) -> RenderPlan {
        pipeline::build_plan(request, &self.config)
    }

    pub fn prepare(&self, request: &RenderRequest) -> Result<PreparedDocument> {
        let inspected_analysis = analysis::analyze_html(&request.html);
        let plan = pipeline::build_plan_from_analysis(request, &self.config, &inspected_analysis);
        let (prepared_html, script_result) = if self.config.allow_scripts {
            script::execute_controlled_scripts_with_result(
                &request.html,
                request.base_url.as_deref(),
                self.config.allow_external_scripts,
                self.config.script_max_count,
                self.config.script_max_total_bytes,
                self.config.script_max_execution_ms,
            )
        } else {
            (request.html.clone(), Default::default())
        };
        let prepared_analysis = analysis::analyze_html(&prepared_html);
        resolver::prepare_document(
            request,
            &self.config,
            prepared_html,
            prepared_analysis,
            plan,
            script_result,
        )
    }

    pub fn layout(&self, request: &RenderRequest) -> Result<LayoutDocument> {
        self.layout_with_viewport(request, LayoutViewport::default())
    }

    pub fn layout_with_viewport(
        &self,
        request: &RenderRequest,
        viewport: LayoutViewport,
    ) -> Result<LayoutDocument> {
        let prepared = self.prepare(request)?;
        if prepared.plan.has_errors() {
            return Err(RenderError::PlanningBlocked(prepared.plan));
        }

        Ok(layout::build_layout_document(
            &prepared.html,
            &prepared,
            viewport,
        ))
    }

    pub fn paginate(&self, request: &RenderRequest) -> Result<PaginatedDocument> {
        self.paginate_with_viewport(request, LayoutViewport::default())
    }

    pub fn paginate_with_viewport(
        &self,
        request: &RenderRequest,
        viewport: LayoutViewport,
    ) -> Result<PaginatedDocument> {
        let layout = self.layout_with_viewport(request, viewport)?;
        Ok(pagination::paginate_layout_document(&layout))
    }

    pub fn render(&self, request: &RenderRequest) -> Result<Vec<u8>> {
        self.render_with_viewport(request, LayoutViewport::default())
    }

    pub fn render_with_viewport(
        &self,
        request: &RenderRequest,
        viewport: LayoutViewport,
    ) -> Result<Vec<u8>> {
        let prepared = self.prepare(request)?;
        if prepared.plan.has_errors() {
            return Err(RenderError::PlanningBlocked(prepared.plan));
        }
        let layout = layout::build_layout_document(&prepared.html, &prepared, viewport);
        let paginated = pagination::paginate_layout_document(&layout);
        Ok(pdf::render_pdf_document(
            &paginated,
            &prepared.images,
            &prepared.fonts,
        ))
    }
}
