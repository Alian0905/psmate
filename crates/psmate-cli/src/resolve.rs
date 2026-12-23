//! 目标解析：命令行给的「名字或键」→ 快照行 id。
//!
//! 规则（Task 15 任务书）：先精确匹配 id（快照行的 id 已含同键多实例的
//! `-2`/`-3` 后缀，等值匹配即可），再按名字精确匹配。命中多个 ⇒
//! [`ResolveError::Ambiguous`]，列「键 项目」对照表让用户改用键——绝不
//! 替用户挑一个（定稿原则 4：不替用户做危险动作）。

use psmate_proto::types::Snapshot;

/// 解析失败：找不到，或者一个名字对上多行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    /// 没有行对得上，带原始输入。
    NotFound(String),
    /// 名字对上多行，(行 id, 项目名) 列表。
    Ambiguous(Vec<(String, Option<String>)>),
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ResolveError::NotFound(query) => write!(f, "not_found: {query}"),
            ResolveError::Ambiguous(pairs) => {
                write!(f, "ambiguous: ")?;
                for (id, project) in pairs {
                    write!(
                        f,
                        "[{id} {}] ",
                        project.clone().unwrap_or_else(|| "-".into())
                    )?;
                }
                Ok(())
            }
        }
    }
}

/// 把 `query` 解析成快照里的一行 id。按键，再按名字，都要求精确匹配。
pub fn resolve_target(snap: &Snapshot, query: &str) -> Result<String, ResolveError> {
    let by_id: Vec<_> = snap.services.iter().filter(|row| row.id == query).collect();
    match by_id.len() {
        1 => return Ok(by_id[0].id.clone()),
        // 防御分支：快照里 id 唯一，多于一行是协议层的 bug，按 ambiguous 拒绝。
        n if n > 1 => {
            return Err(ResolveError::Ambiguous(
                by_id
                    .iter()
                    .map(|row| (row.id.clone(), row.project.clone()))
                    .collect(),
            ));
        }
        _ => {}
    }
    let by_name: Vec<_> = snap
        .services
        .iter()
        .filter(|row| row.name == query)
        .collect();
    match by_name.len() {
        1 => Ok(by_name[0].id.clone()),
        0 => Err(ResolveError::NotFound(query.to_string())),
        _ => Err(ResolveError::Ambiguous(
            by_name
                .iter()
                .map(|row| (row.id.clone(), row.project.clone()))
                .collect(),
        )),
    }
}
