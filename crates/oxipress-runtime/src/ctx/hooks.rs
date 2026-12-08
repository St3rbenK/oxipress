use crate::*;

impl oxipress_hooks::HookContext for Ctx {
    fn hooks(&mut self) -> &mut oxipress_hooks::Hooks<Self> {
        &mut self.hooks
    }
}
