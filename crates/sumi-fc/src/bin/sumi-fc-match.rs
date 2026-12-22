fn main() {
    match sumi_fc::matches(std::env::args().skip(1)) {
        Ok(out) => print!("{out}"),
        Err(e) => {
            eprintln!("sumi-fc-match: {e}");
            std::process::exit(1);
        }
    }
}
