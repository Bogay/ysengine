fn main() {
    cc::Build::new().std("c11").include("src").file("src/parser.c").file("src/scanner.c").warnings(false).compile("tree-sitter-ys");
    println!("cargo:rerun-if-changed=src");
}
