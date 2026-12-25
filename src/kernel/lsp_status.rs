//! 语言服务器的运行状态与后台任务进度，供状态栏显示。

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LspServerPhase {
    #[default]
    Starting,
    Ready,
    /// 进程退出或初始化失败。
    Stopped,
    /// 本机没装，或配置的命令不存在。
    NotFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LspProgressUpdate {
    Begin {
        title: String,
        message: Option<String>,
        percentage: Option<u32>,
    },
    Report {
        message: Option<String>,
        percentage: Option<u32>,
    },
    End,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspTask {
    token: String,
    pub title: String,
    pub message: Option<String>,
    pub percentage: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LspServerStatus {
    /// 状态栏上显示的名字。
    pub name: &'static str,
    pub phase: LspServerPhase,
    /// 服务器说工程还没加载完，这时答“没有”不算数。
    pub is_loading: bool,
    /// 进行中的任务，按开始顺序排列。
    tasks: Vec<LspTask>,
}

impl LspServerStatus {
    pub fn set_phase(&mut self, phase: LspServerPhase) -> bool {
        // 任务属于某一次运行；进程换了或没了，它们不会再收到结束通知。
        let had_tasks = phase != LspServerPhase::Ready && !self.tasks.is_empty();
        if had_tasks {
            self.tasks.clear();
        }
        self.is_loading &= phase == LspServerPhase::Ready;
        let changed = self.phase != phase;
        self.phase = phase;
        changed || had_tasks
    }

    /// 现在问它，答案算不算数。
    pub fn knows_the_project(&self) -> bool {
        self.phase == LspServerPhase::Ready && !self.is_loading
    }

    pub fn update_task(&mut self, token: String, update: LspProgressUpdate) -> bool {
        let index = self.tasks.iter().position(|task| task.token == token);
        match update {
            LspProgressUpdate::Begin {
                title,
                message,
                percentage,
            } => {
                if let Some(index) = index {
                    self.tasks.remove(index);
                }
                self.tasks.push(LspTask {
                    token,
                    title,
                    message,
                    percentage,
                });
                true
            }
            LspProgressUpdate::Report {
                message,
                percentage,
            } => {
                let Some(task) = index.map(|index| &mut self.tasks[index]) else {
                    return false;
                };
                // 协议约定：省略的字段沿用上一次的值。
                let message = message.or_else(|| task.message.clone());
                let percentage = percentage.or(task.percentage);
                let changed = task.message != message || task.percentage != percentage;
                task.message = message;
                task.percentage = percentage;
                changed
            }
            LspProgressUpdate::End => match index {
                Some(index) => {
                    self.tasks.remove(index);
                    true
                }
                None => false,
            },
        }
    }

    /// 最近开始的任务；有百分比的优先，免得同时有几个任务时来回跳。
    pub fn current_task(&self) -> Option<&LspTask> {
        let mut recent = self.tasks.iter().rev();
        recent
            .find(|task| task.percentage.is_some())
            .or(self.tasks.last())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/kernel/lsp_status.rs"]
mod tests;
