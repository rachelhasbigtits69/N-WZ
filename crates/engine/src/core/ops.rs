//! The tool door for the AI and MCP: operations callable by name, as the caller. `tools`: what the actor may call;
//! `call`: checks role, schema and card rule before running; `Run`: whether a `Write` may skip its card. `Read` runs;
//! `Destructive` calls and settings changes always ask.

mod cards;
mod tools;

use rmlx_types::{Actor, Effect, Origin, TokenScope};
use serde_json::Value;

use super::{Core, CoreError};
use crate::access::gates::Refusal;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Run {
    Ask,
    AutoFirst,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolDef {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
    pub effect: Effect,
    pub scope: TokenScope,
}

fn refused(key: &'static str) -> CoreError {
    CoreError::Refused(Refusal::new(key, &[]))
}

impl Core {
    pub async fn tools(&self, actor: &Actor, origin: &Origin) -> Vec<ToolDef> {
        let chat = origin.telegram().map(|(chat, _)| chat);
        let Ok(role) = self.auth.role(actor.user, chat).await else { return Vec::new() };
        tools::TOOLS
            .iter()
            .filter_map(|tool| {
                let op = self.op(tool.name).ok().filter(|op| op.role <= role)?;
                Some(ToolDef {
                    name: tool.name,
                    description: tool.description,
                    input_schema: tools::schema(tool.name, op)?,
                    effect: op.effect,
                    scope: tool.scope,
                })
            })
            .collect()
    }

    pub async fn call(
        &self,
        actor: &Actor,
        origin: &Origin,
        name: &str,
        input: Value,
        run: Run,
    ) -> Result<Value, CoreError> {
        let tool = tools::TOOLS.iter().find(|tool| tool.name == name).ok_or_else(|| refused("ai.unknown_tool"))?;
        let chat = origin.telegram().map(|(chat, _)| chat);
        let op = self.op(tool.name)?;
        self.check(actor, op, None, chat).await?;
        let input = tools::parse(tool.name, input)?;
        let asks = match op.effect {
            Effect::Read => false,
            Effect::Write => run != Run::AutoFirst,
            Effect::Destructive => true,
        };
        let audited = op.effect == Effect::Destructive || tool.name == "answer";
        if asks && !self.confirm(actor, chat, self.card(actor, chat, &input).await?).await? {
            self.audit.record(actor, &op.name, &input.target(), "declined").await;
            return Err(refused("ai.declined"));
        }
        let target = input.target();
        let result = self.run_tool(actor, chat, origin, input).await;
        if audited {
            self.audit.record(actor, &op.name, &target, if result.is_ok() { "ok" } else { "failed" }).await;
        }
        result
    }
}

#[cfg(test)]
mod tests;
