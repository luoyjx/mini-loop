//! Immutable read-only execution plans. Validation and topological sorting precede admission.
use super::{
    Json, Object, Result, Style, number, object, only, optional, progress, schema, string, strings,
    worker::Worker,
};
use std::{collections::BTreeSet, time::Duration};

struct Node {
    id: String,
    kind: String,
    prompt: String,
    needs: Vec<String>,
    schema: Object,
    rounds: usize,
}

pub(super) struct Plan {
    pub name: String,
    pub timeout: Duration,
    nodes: Vec<Node>,
    args: Object,
    result: String,
}

fn id(value: &str) -> Result<String> {
    if value.len() > 128
        || !value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err("invalid workflow or node name".into());
    }
    Ok(value.to_owned())
}

fn output(def: &Object, key: &str) -> Result<Object> {
    let schema = optional(def, key)?.unwrap_or_else(|| object! {"type"=>"object"});
    schema::check(&schema, 0)?;
    Ok(schema)
}

impl Plan {
    pub fn parse(def: &Object, args: Object) -> Result<Self> {
        only(
            def,
            &[
                "name",
                "source",
                "source_version",
                "description",
                "schema_version",
                "input_schema",
                "output_schema",
                "return_from",
                "nodes",
                "policy",
                "budget",
            ],
        )?;
        number(def, "schema_version", 1, 1)?;
        let name = id(string(def, "name")?)?;
        let result = id(string(def, "return_from")?)?;
        let budget = optional(def, "budget")?.unwrap_or_default();
        only(
            &budget,
            &[
                "max_concurrent_agents",
                "max_agents",
                "max_rounds",
                "wall_time_seconds",
                "size_guideline",
                "token_budget",
            ],
        )?;
        number(&budget, "max_concurrent_agents", 4, 4)?;
        let max = number(&budget, "max_agents", 32, 32)?;
        let rounds = number(&budget, "max_rounds", 4, 32)?;
        let wall = match budget.get("wall_time_seconds") {
            None => 900.0,
            Some(value) => value
                .as_f64()
                .filter(|n| *n >= 0.001 && *n <= 3600.0)
                .ok_or("invalid workflow timeout")?,
        };
        if budget.get("token_budget").is_some_and(|n| !n.is_null()) {
            return Err("per-definition token budget is unsupported".into());
        }
        let policy = optional(def, "policy")?.unwrap_or_default();
        only(
            &policy,
            &[
                "allowed_tools",
                "agent_profile",
                "origin_authority_required",
            ],
        )?;
        if policy
            .get("agent_profile")
            .is_some_and(|p| p.as_str() != Some("workflow-readonly"))
            || policy
                .get("origin_authority_required")
                .is_some_and(|p| p.as_str() != Some("explicit_human"))
        {
            return Err(
                "workflow requires the read-only profile and explicit human authority".into(),
            );
        }
        if policy.contains_key("allowed_tools") {
            let tools = strings(&policy, "allowed_tools")?;
            if tools.len() != 2
                || !tools.iter().any(|s| s == "glob")
                || !tools.iter().any(|s| s == "read_file")
            {
                return Err("workflow tools must be exactly read_file and glob".into());
            }
        }
        let input = output(def, "input_schema")?;
        schema::validate(&input, &Json::Object(args.clone()))?;
        let expected = output(def, "output_schema")?;
        let nodes = def
            .get("nodes")
            .and_then(Json::as_array)
            .filter(|a| !a.is_empty() && a.len() <= max)
            .ok_or("expected 1..max_agents nodes")?;
        let mut pending = Vec::new();
        let mut seen = BTreeSet::new();
        for v in nodes {
            let node = v.as_object().ok_or("node must be an object")?;
            only(
                node,
                &[
                    "id",
                    "kind",
                    "prompt_template",
                    "needs",
                    "max_rounds",
                    "items_from",
                    "output_schema",
                ],
            )?;
            let key = id(string(node, "id")?)?;
            if !seen.insert(key.clone()) {
                return Err(format!("duplicate node id {key}"));
            }
            let kind = string(node, "kind")?;
            if !matches!(kind, "agent" | "verify" | "reduce")
                || node.get("items_from").is_some_and(|n| !n.is_null())
            {
                return Err("unsupported node kind or mapping".into());
            }
            let needs = if node.contains_key("needs") {
                strings(node, "needs")?
            } else {
                vec![]
            };
            if needs.len() != needs.iter().collect::<BTreeSet<_>>().len() {
                return Err("duplicate dependency".into());
            }
            let prompt = match node.get("prompt_template") {
                None => String::new(),
                Some(Json::Str(s)) => s.clone(),
                _ => return Err("prompt_template must be text".into()),
            };
            let schema = output(node, "output_schema")?;
            if key == result
                && !schema::equal(&Json::from(schema.clone()), &Json::from(expected.clone()))
            {
                return Err("return schema mismatch".into());
            }
            let limit = match node.get("max_rounds") {
                Some(Json::Null) => rounds,
                _ => number(node, "max_rounds", rounds, rounds)?,
            };
            pending.push(Node {
                id: key,
                kind: kind.into(),
                prompt,
                schema,
                needs,
                rounds: limit,
            });
        }
        if !seen.contains(&result) {
            return Err("unknown return node".into());
        }
        // At most 32 nodes. Stable order makes budget use and dependency delivery reproducible.
        let mut nodes = Vec::new();
        seen.clear();
        while !pending.is_empty() {
            let index = pending
                .iter()
                .position(|n| n.needs.iter().all(|d| seen.contains(d)))
                .ok_or("cycle or missing dependency")?;
            let next = pending.remove(index);
            seen.insert(next.id.clone());
            nodes.push(next);
        }
        Ok(Self {
            name,
            nodes,
            args,
            result,
            timeout: Duration::from_secs_f64(wall),
        })
    }

    pub fn run(self, worker: &Worker<'_>, run: &str) -> Result<Object> {
        let mut artifacts = Object::new();
        for (index, node) in self.nodes.into_iter().enumerate() {
            worker.check()?;
            let incoming: Object = node
                .needs
                .iter()
                .filter_map(|k| artifacts.get(k).map(|v| (k, v.clone())))
                .collect();
            let request = object! {"node_id"=>&node.id,"kind"=>&node.kind,"prompt_template"=>node.prompt,
            "args"=>self.args.clone(),"dependencies"=>incoming,"output_schema"=>node.schema.clone()};
            progress(
                worker.session,
                run,
                object! {"current_node"=>&node.id,"attempts_used"=>index+1},
            )?;
            let value = worker.artifact(&request, node.rounds, &node.schema)?;
            schema::validate(&node.schema, &value)?;
            if node.kind == "verify"
                && value.get("status").and_then(Json::as_str) == Some("refuted")
            {
                return Err(format!("node {} refuted its input", node.id));
            }
            artifacts.insert(node.id, value);
            if artifacts.write(Style::COMPACT).len() > 64 * 1024 {
                return Err("workflow artifacts exceed 64 KiB".into());
            }
            progress(
                worker.session,
                run,
                object! {"artifacts"=>artifacts.clone()},
            )?;
        }
        Ok(object! {"output"=>artifacts.remove(&self.result),"current_node"=>Json::Null})
    }
}
