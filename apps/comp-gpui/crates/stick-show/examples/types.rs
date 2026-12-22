//! Prints the TypeScript declarations of the data model.

use stick_show::*;
use ts_rs::TS;

macro_rules! print_types {
    ($($name:ty),* $(,)?) => { $( println!("export {}\n", <$name>::decl()); )* };
}

fn main() {
    println!("// Made by `pnpm build:engine` from show-engine/src. Do not edit.\n");
    println!("export type Id = string");
    println!("/** '#rrggbb', lower case. */\nexport type Hex = string");
    println!("export type Seconds = number\n");
    println!("export type Kind =");
    for kind in ["glow", "sweep", "ripple", "wave", "fill", "pulse", "sparkle", "flow", "turns", "meter", "paint"] {
        println!("  | '{kind}'");
    }
    println!("\n/** The ids of data/displays.json. */");
    let ids: Vec<String> = displays().iter().map(|display| format!("'{}'", display.id)).collect();
    println!("export type DisplayId = {}\n", ids.join(" | "));
    print_types!(
        Show,
        Link,
        Stop,
        Grid,
        Anchor,
        Track,
        Block,
        On,
        Blend,
        Part,
        Target,
        Look,
        Value,
        Rate,
        Per,
        Colors,
        ColorBy,
        Move,
        Shape,
        Point,
        Band,
        Music,
        MusicFile,
        Section,
        SectionKind,
        Envelopes,
        Hits,
        Confidence,
        Pattern,
        Screens,
        ScreenTrack,
        ScreenBlock,
        After,
        ScreenClip,
        Made,
        SceneSide,
        Scene,
        SceneStage,
        SceneItem,
        ScenePaint,
        Motion,
        ScreenImage,
        MediaFile,
        MediaKind,
        VideoInfo,
        DisplayTrack,
        VideoBlock,
        VideoFit,
        Focus,
        Display,
        DisplayCue,
        VideoCue,
        Manifest,
        PackageFile,
        FileRole,
        Catalog,
        KindInfo,
        ControlInfo,
        ControlInput,
        Unit,
        ChoiceOption,
        PresetInfo,
        PadMode,
        Palette,
        MomentInfo,
        MomentBlock,
        Layer,
        Layout,
        Led,
        LedPart,
    );
}
