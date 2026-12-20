#[derive(Clone, Debug)]
pub struct Error {
    pub status: i32,
    pub message: String,
}
pub type Result<T> = std::result::Result<T, Error>;
pub fn check(status: i32) -> Result<()> {
    if status == crate::protocol::Status::Ok as i32 {
        Ok(())
    } else {
        Err(Error {
            status,
            message: format!("native runtime status={status}"),
        })
    }
}

impl Error {
    pub fn invalid_argument(error: impl std::fmt::Display) -> Self {
        Self {
            status: crate::protocol::Status::InvalidArgument as i32,
            message: format!("{error:#}"),
        }
    }
}
