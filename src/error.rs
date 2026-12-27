use std::fmt;

/// 出错的种类决定怎么处理：Control 是参数问题，与连接无关；Link 表示连接已断。
#[derive(Debug, Clone)]
pub enum Error {
    Control(String),
    Amp(String),
    Timeout,
    UnknownSymbol(String),
    Link(String),
}
pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Control(s) | Error::Amp(s) | Error::Link(s) => f.write_str(s),
            Error::Timeout => f.write_str("Timed out waiting for the amp to answer."),
            Error::UnknownSymbol(s) => write!(f, "Unknown symbol {s:?} on this firmware."),
        }
    }
}
impl std::error::Error for Error {}

pub fn control<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::Control(text.into()))
}
