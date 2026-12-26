# Pushable-blocks biome art concepts

Art-direction exploration for the pushable-block / lethal-hazard biome, produced with a
Gemini 4 Neon subagent from captures of the current game. Kept for history.

- `screens/round1` — first captures (blocks + ice/rivers/road).
- `screens/round2` — second-round captures with scenery/foliage (blocks, ice, snow_walk,
  rivers, road_hop, grass_walk, lobby).
- `gemini_prompt1..4.txt` — the exact invocations used (paths refer to where the scratch
  copies lived under `tmp/` at the time).
- `gemini_response*.txt` — the model's written responses.
- `lava_biome_concepts.html`, `lava_biome_directions_2..4.html` and the `*_tiles.svg`
  sheets — the interactive concept boards and tile sheets.

Outcome so far: the creator liked **Allotment Meltdown** (round 4) best, but wants it
pushed towards a real English village allotment (runner beans on frames, vegetable
patches) and away from the "Miracle-Gro"/mad-scientist cartoon fertiliser direction.

## Round 5: English village allotment

Prompted Gemini 4 Neon with the creator's feedback to rework Allotment Meltdown into
authentic English village allotments (runner beans on cane frames, vegetable patches) and
drop the Miracle-Gro / mad-scientist fertiliser angle. The 3 new variations are in
`gemini_response5.txt`, `allotment_directions_5.html` and `allotment_directions_5_tiles.svg`:

1. **Plot 14: Bonfire Clearing** — autumn clearing day, smouldering bonfire trench; zinc
   cold-frame troughs as blocks; terracotta brick paths + dark loam.
2. **Water-Butt Burst** — rain-flooded duckweed ditches; honey-oak duckboard crates;
   York-stone flags + straw-mulched beds + olive-teal water.
3. **Show-Day Compost Pit** — village produce show, steaming wet compost trench; crimson
   show-produce crates; flint-slate lane + peat beds + fete bunting.

## Round 6: Fire in the allotment

Creator chose the fire direction (the clearest hazard to read at a glance, and a good fit
for a road-air-style smoke/heat/ember fluid field) and asked for 3 distinct visual
identities for it. Prompt is `gemini_prompt6.txt`, response `gemini_response6.txt`,
board `allotment_fire_directions_6.html`, tile sheet `allotment_fire_directions_6_tiles.svg`:

1. **Blight-Burn Trench** — late-autumn potato-blight/stalk clearing fire in a brick-path
   trench; galvanised zinc cold-frame blocks; terracotta brick + dark loam + cool zinc.
2. **Frost-Night Smudge** — April frost snap; sunken paraffin heaters in drainage
   channels at twilight; honey-ochre wooden seed crates; frost-slate + indigo peat.
3. **Runaway Compost Flare** — dry August heatwave; self-heating compost trench flares up;
   weathered allotment-teal iron crates; Cotswold stone + straw-mulched beds + bunting.

Chosen direction: **Identity 3, Runaway Compost Flare** (round 6). Build-out plan: `docs/fire-biome.md`.

## Round 7: cleanliness review

Reviewed an implementation capture of the Identity 3 fire biome against the calm other
biomes; the breakdown is in `gemini_response7.txt` / `gemini_prompt7.txt`. It drove a cleanup:
flat flagstone checker with almost no seams, flat tilled beds with one soft furrow, solid
hedgerow walls (no per-tile post/wire pattern), sparse muted crop/runner-bean props (16% / 4%),
muted crop colours, and a cleaner layered fire tile (char bed -> red lobes -> orange band ->
lower-centre yellow core). The fire biome basis is now in `windows/src/fire_biome.rs`.
