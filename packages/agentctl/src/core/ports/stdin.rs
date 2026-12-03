/// 標準入力（hook が JSON を受け取る）。読めなければ空。
pub trait Stdin {
    fn read_all(&self) -> String;
}
