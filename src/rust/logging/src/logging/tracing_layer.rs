use super::{Event, Level, LogContext};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;
use tracing::{
    Event as TraceEvent, Subscriber,
    field::{Field, Visit},
};
use tracing_subscriber::{
    Layer,
    layer::Context,
    prelude::*,
    registry::{LookupSpan, Registry},
};

struct LogLayer {
    context: std::sync::Arc<LogContext>,
}

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for LogLayer {
    fn on_new_span(
        &self,
        attributes: &tracing::span::Attributes<'_>,
        id: &tracing::span::Id,
        ctx: Context<'_, S>,
    ) {
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(fields.values);
        }
    }
    fn enabled(&self, metadata: &tracing::Metadata<'_>, _: Context<'_, S>) -> bool {
        level(metadata.level()).is_some_and(|level| self.context.enabled(level))
    }

    fn on_event(&self, event: &TraceEvent<'_>, ctx: Context<'_, S>) {
        let metadata = event.metadata();
        let Some(level) = level(metadata.level()) else {
            return;
        };
        if !self.context.enabled(level) {
            return;
        }
        let mut fields = Fields::default();
        if let Some(scope) = ctx.event_scope(event) {
            for span in scope.from_root() {
                if let Some(parent) = span.extensions().get::<BTreeMap<String, Value>>() {
                    fields.values.extend(parent.clone());
                }
            }
        }
        event.record(&mut fields);
        let row = Event::new(
            level,
            metadata.target(),
            metadata.module_path().unwrap_or("-"),
            metadata.line().unwrap_or_default(),
            fields.message.clone(),
            fields.message,
            fields.values,
        );
        let _ = self.context.publish_auto(row, Duration::from_secs(30));
    }
}

fn level(level: &tracing::Level) -> Option<Level> {
    match *level {
        tracing::Level::TRACE => Some(Level::Trace),
        tracing::Level::DEBUG => Some(Level::Debug),
        tracing::Level::INFO => Some(Level::Info),
        tracing::Level::WARN => Some(Level::Warning),
        tracing::Level::ERROR => Some(Level::Error),
    }
}

#[derive(Default)]
struct Fields {
    message: String,
    values: BTreeMap<String, Value>,
}

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let value = format!("{value:?}");
        if field.name() == "message" {
            self.message = value;
        } else {
            self.values
                .insert(field.name().to_owned(), Value::String(value));
        }
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = value.to_owned();
        } else {
            self.values
                .insert(field.name().to_owned(), Value::String(value.to_owned()));
        }
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.put(field, value.into());
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.put(field, value.into());
    }
    fn record_bool(&mut self, field: &Field, value: bool) {
        self.put(field, value.into());
    }
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.put(
            field,
            serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number),
        );
    }
}

impl Fields {
    fn put(&mut self, field: &Field, value: Value) {
        if field.name() == "message" {
            self.message = value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned);
        } else {
            self.values.insert(field.name().to_owned(), value);
        }
    }
}

pub(super) fn dispatch(context: std::sync::Arc<LogContext>) -> tracing::Dispatch {
    let subscriber = Registry::default().with(LogLayer { context });
    tracing::Dispatch::new(subscriber)
}
