use crate::kernel::Action;

use super::DispatchResult;

impl super::Store {
    pub(super) fn reduce_search_action(&mut self, action: Action) -> DispatchResult {
        match action {
            Action::SearchAppend(ch) => {
                DispatchResult::changed(self.state.search.append_query_char(ch))
            }
            Action::SearchBackspace => DispatchResult::changed(self.state.search.backspace_query()),
            Action::SearchStarted { search_id } => {
                DispatchResult::changed(self.state.search.set_active_search_id(search_id))
            }
            Action::SearchMessage(msg) => {
                DispatchResult::changed(self.state.search.apply_message(msg))
            }
            _ => unreachable!("non-search action passed to reduce_search_action"),
        }
    }
}
