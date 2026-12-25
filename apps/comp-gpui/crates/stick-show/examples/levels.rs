//! Prints the levels a stick gets at one time: `cargo run --example levels -- FILE.lightshow.json SECONDS`

use stick_show::{Guard, Player, Sticks, light_to_level, read_show};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let file = args.next().ok_or("which .lightshow.json?")?;
    let seconds: f64 = args.next().map_or(Ok(0.0), |text| text.parse())?;
    let read = read_show(&std::fs::read_to_string(file)?)?;
    for note in &read.notes {
        eprintln!("{} {}", note.path, note.text);
    }
    let frame = Player::new(&read.show, Sticks::Both, Guard::On).frame(seconds);
    for (led, (left, right)) in frame.left.iter().zip(&frame.right).enumerate() {
        let levels = |rgb: &[f32; 3]| rgb.map(light_to_level);
        println!("{led:2}  left {:?}  right {:?}", levels(left), levels(right));
    }
    Ok(())
}
