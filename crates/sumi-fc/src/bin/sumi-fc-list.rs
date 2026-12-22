fn main() {
    match sumi_fc::list(std::env::args().skip(1)) {
        Ok(out) => print!("{out}"),
        Err(e) => {
            eprintln!("sumi-fc-list: {e}");
            std::process::exit(1);
        }
    }
}
