mod syntax;

fn main() {
    let mut count = 0;
    for path in std::env::args().skip(1) {
        let text = std::fs::read(&path).expect("a file");
        count += syntax::parser::Parser::file(&path, text).len();
    }
    println!("{count} definitions");
}
