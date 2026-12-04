use std::io::Read;

use crate::core::ports::stdin::Stdin;

pub struct RealStdin;

impl Stdin for RealStdin {
    fn read_all(&self) -> String {
        let mut text = String::new();
        // 読めない（端末のまま閉じた、UTF-8 でない）ときは空。hook は、入力が読めなくても Claude を止めない
        let _ = std::io::stdin().take(1 << 20).read_to_string(&mut text);
        text
    }
}
