fn bind(game: &mut Game<'_>, dimension: &str) {
    if dimension != "minecraft:overworld" {
        return;
    }
    let locator = if game.settings.mods.disabled.contains("roadweaver")
        || (cfg!(mcr_mod = "country_roads") && game.on("country_roads"))
    {
        None
    } else if game.dim.id() == dimension {
        game.end.locator()
    } else {
        game.levels.parked_locator_of(dimension)
    };
    crate::game::roadweaver_survey::bind(game.level.seed, locator.as_ref());
}
