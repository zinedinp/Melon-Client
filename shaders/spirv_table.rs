// Melon's shaders as SPIR-V by [`Shader`], from the including crate's
// `OUT_DIR` (built by `shaders/spirv.rs`). Included where `Shader` is in
// scope.

/// `shader`'s SPIR-V.
fn spirv_of(shader: Shader) -> &'static majestix_vk::Spirv<'static> {
    macro_rules! table {
        ($($name:ident => $file:literal,)*) => {
            match shader {
                $(Shader::$name => {
                    static CODE: majestix_vk::Spirv<'static> = melon_base::built_shader!($file);
                    &CODE
                })*
            }
        };
    }
    table! {
        SkyVert => "sky.vert",
        SkyFrag => "sky.frag",
        BlurVert => "blur.vert",
        BlurFrag => "blur.frag",
        PackComposeFrag => "pack_compose.frag",
        SkyDiscVert => "skydisc.vert",
        SkyDiscFrag => "skydisc.frag",
        SkyOccluderVert => "sky_occluder.vert",
        SkyOccluderFrag => "sky_occluder.frag",
        BlitSkyFrag => "blit_sky.frag",
        BlitCloudsFrag => "blit_clouds.frag",
        BlitCloudsOitBoundsFrag => "blit_clouds_oit_bounds.frag",
        BlitCloudsOitTransmittanceFrag => "blit_clouds_oit_transmittance.frag",
        BlitCloudsOitAccumulateFrag => "blit_clouds_oit_accumulate.frag",
        WorldVert => "world.vert",
        WorldIndirectVert => "world_indirect.vert",
        WeatherVert => "weather.vert",
        ParticleVert => "particle.vert",
        LinesVert => "lines.vert",
        WorldFrag => "world.frag",
        WorldCelestialFrag => "world_celestial.frag",
        WorldLightningFrag => "world_lightning.frag",
        WorldSkyGlowFrag => "world_sky_glow.frag",
        WorldGlintFrag => "world_glint.frag",
        WorldSolidFrag => "world_solid.frag",
        WorldCutoutTerrainFrag => "world_cutout_terrain.frag",
        WorldTranslucentTerrainFrag => "world_translucent_terrain.frag",
        WorldWeatherFrag => "world_weather.frag",
        WorldCrumblingFrag => "world_crumbling.frag",
        WorldCloudsFrag => "world_clouds.frag",
        WorldWaterMaskFrag => "world_water_mask.frag",
        WorldScrollFrag => "world_scroll.frag",
        WorldBorderFrag => "world_border.frag",
        WorldOutlineFrag => "world_outline.frag",
        WorldTranslucentTerrainOitBoundsFrag => "world_translucent_terrain_oit_bounds.frag",
        WorldTranslucentTerrainOitTransmittanceFrag => "world_translucent_terrain_oit_transmittance.frag",
        WorldTranslucentTerrainOitAccumulateFrag => "world_translucent_terrain_oit_accumulate.frag",
        WorldOitBoundsFrag => "world_oit_bounds.frag",
        WorldOitTransmittanceFrag => "world_oit_transmittance.frag",
        WorldOitAccumulateFrag => "world_oit_accumulate.frag",
        WorldWeatherOitBoundsFrag => "world_weather_oit_bounds.frag",
        WorldWeatherOitTransmittanceFrag => "world_weather_oit_transmittance.frag",
        WorldWeatherOitAccumulateFrag => "world_weather_oit_accumulate.frag",
        OitCullFrag => "oit_cull.frag",
        OitCompositeFrag => "oit_composite.frag",
        TerrainVert => "terrain.vert",
        TerrainIndirectVert => "terrain_indirect.vert",
        TranslucentVert => "translucent.vert",
        ExpandComp => "expand.comp",
        HizComp => "hiz.comp",
        HizLevelComp => "hiz_level.comp",
        OcclusionSelectComp => "occlusion_select.comp",
        OcclusionComp => "occlusion.comp",
        CompactComp => "compact.comp",
    }
}
