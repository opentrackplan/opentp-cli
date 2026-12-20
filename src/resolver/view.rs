//! Read-only traversal of a single loaded plan. Selection never expands fields.
//! Shape owns any merged definitions only for the lifetime of a projection.
use super::{Resolved, Shape, Target};
use crate::{config::plan::Plan, model::Event};

#[derive(Clone, Copy)]
pub struct PlanView<'p> {
    pub plan: &'p Plan,
}

#[derive(Clone, Copy)]
pub struct EventView<'p> {
    pub event: &'p Event,
    pub resolved: &'p Resolved,
    plan: &'p Plan,
}

#[derive(Clone, Copy)]
pub struct TargetView<'p> {
    pub target: &'p Target,
    event: &'p Event,
    plan: &'p Plan,
}

impl Plan {
    pub fn view(&self) -> PlanView<'_> {
        PlanView { plan: self }
    }
}

impl<'p> PlanView<'p> {
    pub fn types(self) -> impl Iterator<Item = (&'p str, &'p super::types::Definition)> {
        self.plan
            .types
            .declarations
            .iter()
            .map(|(id, def)| (id.as_str(), def))
    }

    pub fn project(self, field: &serde_json::Value) -> serde_json::Value {
        let mut f = field.clone();
        if self.plan.profile() == crate::Spec::December {
            super::shape::project_children(&mut f, self.plan)
        }
        f
    }

    pub fn event(self, event: &'p Event) -> EventView<'p> {
        EventView {
            event,
            resolved: event.resolved(&self.plan.config, &self.plan.dicts),
            plan: self.plan,
        }
    }

    pub fn events(self) -> impl Iterator<Item = EventView<'p>> {
        self.plan.events.iter().map(move |e| self.event(e))
    }
}

impl<'p> EventView<'p> {
    fn wrap(self, target: &'p Target) -> TargetView<'p> {
        TargetView {
            target,
            event: self.event,
            plan: self.plan,
        }
    }

    pub fn target(self, name: &str) -> Option<TargetView<'p>> {
        self.resolved.targets.get(name).map(|t| self.wrap(t))
    }

    pub fn targets(self) -> impl Iterator<Item = TargetView<'p>> {
        self.resolved.targets.values().map(move |t| self.wrap(t))
    }
}

impl<'p> TargetView<'p> {
    pub fn id(self) -> &'p str {
        &self.target.target
    }

    pub fn version(self, id: &str) -> Option<Shape<'p>> {
        let t = self.target;
        let version = t
            .versions
            .get(id)
            .or_else(|| t.versions.get(t.aliases.get(id)?))?;
        Some(Shape::new(self.plan, t, version))
    }

    pub fn current(self) -> Result<Shape<'p>, String> {
        self.version(&self.target.current).ok_or_else(|| {
            format!(
                "Unresolved current version for {} on {}",
                self.event.key,
                self.id()
            )
        })
    }

    pub fn versions(self) -> impl Iterator<Item = Shape<'p>> {
        self.target
            .versions
            .values()
            .map(move |v| Shape::new(self.plan, self.target, v))
    }
}
