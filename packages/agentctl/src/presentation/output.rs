use crate::core::commands::Output;
use crate::core::error::Result;

/// 標準出力に出す文字列。人が読む形では、整形した JSON にする。
pub fn render(output: &Output, json: bool) -> Result<String> {
    Ok(match output {
        Output::Json(value) if json => format!("{value}\n"),
        Output::Json(value) => format!("{value:#}\n"),
    })
}
