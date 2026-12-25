use renderer::Options;

fn main() -> anyhow::Result<()> {
    renderer::run(Options::from_args(std::env::args().skip(1))?)
}
