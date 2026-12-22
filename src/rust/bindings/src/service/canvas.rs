//! The 2D context and its canvas retain each other only via V8 heap edges.
//! Rust tracks the associated owner-local handles; pixels live in the tree.
use super::{Argument, Kind, Output, Session, Value, graph::Edge};
use pyv8c_web::tree::{NodeId, canvas::Surface};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Contexts {
    by_canvas: HashMap<u64, u64>,
    by_context: HashMap<u64, u64>,
}

impl Contexts {
    pub fn release(&mut self, handle: u64) {
        if let Some(canvas) = self.by_context.remove(&handle) {
            self.by_canvas.remove(&canvas);
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn bindings_external_bytes(s: &Session) -> usize {
    s.external_bytes()
}

impl Session {
    pub(crate) fn external_bytes(&self) -> usize {
        self.services.tree.external_bytes()
    }
    pub(super) fn canvas_context(&mut self, canvas: u64, args: &[Argument]) -> Option<Output> {
        if args.first()?.text()? != "2d" {
            return self.output(Value::Null);
        }
        let brand = self.class_id("CanvasRenderingContext2D")?;
        let handle = if let Some(&id) = self.services.canvases.by_canvas.get(&canvas) {
            id
        } else {
            let alpha = !matches!(args.get(1), Some(Argument::Bool(false)));
            let node = *self.services.graph.nodes.get(&canvas)?;
            let object = self.services.tree.create_canvas_context(node, alpha);
            let id = self.insert(object);
            self.services.canvases.by_canvas.insert(canvas, id);
            self.services.canvases.by_context.insert(id, canvas);
            self.services.graph.retain(id, canvas, Edge::SameObject);
            id
        };
        Some(Output {
            kind: Kind::Object,
            brand,
            handle,
            ..Default::default()
        })
    }
    pub(crate) fn context_canvas(&self, id: u64) -> Option<u64> {
        self.services.canvases.by_context.get(&id).copied()
    }
    fn context_node(&self, id: u64) -> Option<NodeId> {
        self.services
            .graph
            .nodes
            .get(&self.context_canvas(id)?)
            .copied()
    }
    pub(crate) fn canvas_surface(&mut self, id: u64) -> Option<&mut Surface> {
        self.services.tree.canvas_surface(self.context_node(id)?)
    }
    pub(crate) fn canvas_save(&mut self, id: u64) -> Option<()> {
        self.services.tree.canvas_save(self.context_node(id)?);
        Some(())
    }
    pub(crate) fn canvas_reset(&mut self, id: u64) -> Option<()> {
        self.services.tree.canvas_reset(self.context_node(id)?);
        Some(())
    }
    pub(crate) fn canvas_color(&mut self, id: u64, input: &str) -> Option<()> {
        let node = self.context_node(id)?;
        let viewport = if input.trim().eq_ignore_ascii_case("currentcolor") {
            self.services.viewport(node)
        } else {
            None
        };
        self.services.tree.canvas_fill_style(node, input, viewport)
    }
    pub(crate) fn canvas_rect(&mut self, id: u64, clear: bool, rect: [f64; 4]) -> Option<()> {
        let node = self.context_node(id)?;
        self.services.tree.canvas_rect(node, clear, rect);
        Some(())
    }
    pub(crate) fn canvas_data_url(&self, canvas: u64) -> Option<String> {
        let node = *self.services.graph.nodes.get(&canvas)?;
        Some(self.services.tree.canvas_data_url(node))
    }
}
