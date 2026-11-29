// rawr
// iced-parity: unhashed ice_pokedex
//
// pokedex's boot fetches a random Pokémon over the network. The emulator runs
// that task: pokedex.ice waits for it in Zen mode and expects the loaded
// screen's "Keep searching!" button. Which Pokémon loads differs between runs,
// so `ice_pokedex`'s frame hash isn't compared, only that it passed. The
// simulator runs no tasks, so this test checks the loading screen, whose frame
// is the same in every run.

#[test]
fn sim_pokedex() {
    let (state, _boot) = Pokedex::new();
    {
        let mut ui = iced_test::Simulator::with_size(
            iced_test::core::Settings::default(),
            (1024.0, 768.0),
            Pokedex::view(&state),
        );
        if ui.find("Searching for Pokémon...").is_err() {
            stop("sim_pokedex", "expect \"Searching for Pokémon...\"");
        }
    }
    let mut ui = iced_test::Simulator::with_size(
        iced_test::core::Settings::default(),
        (1024.0, 768.0),
        Pokedex::view(&state),
    );
    let frame = match ui.snapshot(&iced_test::core::Theme::Light) {
        Ok(frame) => frame,
        Err(error) => panic!("the headless renderer draws the final frame: {error}"),
    };
    if let Err(error) = frame.matches_hash("target/iced-parity/snapshots/sim_pokedex") {
        panic!("the example's target directory is writable: {error}");
    }
    println!("iced-parity sim_pokedex passed");
}
