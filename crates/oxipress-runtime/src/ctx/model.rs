use crate::*;

impl oxipress_model::user::UserContext for Ctx {
    fn blog_prefix(&self) -> String {
        self.database.prefix().to_string()
    }
}
