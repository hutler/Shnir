use std::path::PathBuf;
fn main() {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let Some(first) = args.next() else {
        eprintln!("diagnose <crash.dmp> [image] [pdb] | <image-or-pdb> ...");
        std::process::exit(2)
    };
    let rest: Vec<_> = args.collect();
    if first
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("dmp"))
    {
        println!("{}", shnir_win::inspect(&first, &rest))
    } else {
        for p in std::iter::once(first).chain(rest) {
            println!("{}", shnir_win::identity(&p))
        }
    }
}
