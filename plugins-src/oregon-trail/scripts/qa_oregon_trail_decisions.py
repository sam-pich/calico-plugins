#!/usr/bin/env python3
import argparse
import base64
import json
import os
import sys
import urllib.error
import urllib.request
from pathlib import Path

DECISIONS_ENDPOINT = "https://generativelanguage.googleapis.com/v1beta/decisions"
DEFAULT_MODEL = "gemini-decision-2"

QA_QUESTIONS = {
    "wagon_wheels_and_oxen_visibly_animate": {
        "type": "noul",
        "instructions": (
            "Comparing the sequential trail travel frames (Frame 2 and Frame 3), do the covered wagon's spoked wheels, "
            "yoked oxen legs, dust puffs, clouds, and scrolling prairie terrain clearly move between frames?"
        ),
    },
    "woodblock_1848_aesthetic_authentic": {
        "type": "noul",
        "instructions": (
            "Does the Oregon Trail viewport look like crisp 1848 woodblock / Obra Dinn engraving art tailored for E-Ink "
            "(covered wagon canopy ribs, spoked wheels, yoked oxen, Chimney Rock / Rockies / mesas / Mt. Hood)?"
        ),
    },
    "activity_scenes_visually_distinct": {
        "type": "noul",
        "instructions": (
            "Across Fort Store (Frame 1), Prairie Travel (Frames 2-3), River Crossing (Frame 4), Night Campfire (Frame 5), "
            "Frontier Hunt in Mountain Snow (Frame 6), and Grave / Victory (Frames 7-8), is each scene immediately recognizable?"
        ),
    },
    "ledger_card_readable_and_unclipped": {
        "type": "noul",
        "instructions": (
            "In the left-hand frontier ledger card across all 9 frames (both light day mode and inverted dark night/camp/grave mode), "
            "are the mileage counter, date/weather, party health, food/oxen/cash, next landmark, and progress bar sharp and unclipped?"
        ),
    },
    "zero_ui_overlap_or_border_clipping": {
        "type": "noul",
        "instructions": (
            "Across all 9 screenshots, are the header, status banner, woodblock panorama, action cards, buttons, and pager "
            "completely free of overlapping text, broken borders, or cut-off labels?"
        ),
    },
    "biggest_remaining_weakness": {
        "type": "choice",
        "instructions": "Identify the single biggest visual or UX flaw remaining across the 9 Oregon Trail screenshots, if any.",
        "criteria": {
            "none_ship_ready": "No major flaws remain; ready to ship to E-Ink hardware.",
            "wagon_or_oxen_anatomy": "Covered wagon or oxen silhouettes look awkward, clipped, or poorly proportioned.",
            "ledger_card_crowding": "Left frontier ledger card text feels cramped, truncated, or too close to borders.",
            "river_or_hunt_scene_unclear": "River crossing, campfire, fort, or hunt scene looks unclear or overly crude.",
            "weather_or_night_contrast": "Night campfire, grave, or snow/blizzard frames have poor contrast or muddy dither.",
            "action_cards_or_buttons_issue": "Bottom cards or action buttons have awkward text, truncation, or bad hierarchy.",
        },
    },
    "overall_oregon_trail_quality": {
        "type": "score",
        "instructions": (
            "Rate the overall visual craft, low-FPS E-Ink animation energy, and playability of this Oregon Trail Kindle plugin."
        ),
        "criteria": [
            "0: Broken or unusable UI/art",
            "1: Rough prototype with major visual flaws",
            "2: Playable but noticeably crude or crowded",
            "3: Strong stylized 1848 woodblock E-Ink game with minor polish left",
            "4: Exceptional museum-grade E-Ink Oregon Trail showcase, ready to ship",
        ],
    },
}


def build_payload(preview_dir: Path, model: str) -> dict:
    frames = [
        ("oregon_00_title.png", "Frame 0: Oregon Trail title screen"),
        ("oregon_01_fort_store.png", "Frame 1: Matt's General Store / Fort trading post"),
        ("oregon_02_travel_cel0_settle.png", "Frame 2: Prairie travel 4-tone woodblock settle cel"),
        ("oregon_03_travel_cel2_fast.png", "Frame 3: Prairie travel 1-bit Fast DU moving cel (wheels/oxen/dust)"),
        ("oregon_04_river_crossing.png", "Frame 4: Kansas River crossing with foaming rapids"),
        ("oregon_05_campfire_night.png", "Frame 5: Night campfire rest (dark inverted ledger + smoke)"),
        ("oregon_06_mountain_snow_hunt.png", "Frame 6: Rocky Mountains snow + frontier bison hunt"),
        ("oregon_07_grave_epitaph.png", "Frame 7: Prairie tombstone & epitaph screen"),
        ("oregon_08_victory_oregon.png", "Frame 8: Victory arrival in Willamette Valley, Oregon City"),
    ]
    inputs = [
        {
            "type": "text",
            "text": (
                "You are strictly QA-ing a Kindle Paperwhite E-Ink Oregon Trail WASM plugin that uses intentional "
                "low-FPS 1848 woodblock / Obra Dinn animation (1-bit DU fast cels + 4-tone GLR16 settle frames). "
                "Inspect all 9 screenshots carefully and critically."
            ),
        }
    ]
    missing = []
    for fname, caption in frames:
        fpath = preview_dir / fname
        if not fpath.is_file():
            missing.append(str(fpath))
            continue
        b64 = base64.b64encode(fpath.read_bytes()).decode("ascii")
        inputs.append({"type": "text", "text": caption})
        inputs.append({"type": "image", "data": b64, "mime_type": "image/png"})
    if missing:
        raise FileNotFoundError(f"Missing Oregon Trail preview frames: {', '.join(missing)}")
    return {"model": model, "input": inputs, "questions": QA_QUESTIONS}


def main() -> int:
    parser = argparse.ArgumentParser(description="Run Gemini Decisions API QA on Oregon Trail cels.")
    parser.add_argument("--preview-dir", type=Path, required=True)
    parser.add_argument("--model", default=DEFAULT_MODEL)
    parser.add_argument("--output-json", type=Path, default=None)
    args = parser.parse_args()

    api_key = os.environ.get("GEMINI_API_KEY") or os.environ.get("GOOGLE_API_KEY")
    if not api_key:
        print("ERROR: GEMINI_API_KEY is not set.", file=sys.stderr)
        return 2

    payload = build_payload(args.preview_dir, args.model)
    encoded = json.dumps(payload).encode("utf-8")
    req = urllib.request.Request(
        DECISIONS_ENDPOINT,
        data=encoded,
        headers={"x-goog-api-key": api_key, "Content-Type": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=60) as resp:
            body = resp.read().decode("utf-8")
    except urllib.error.HTTPError as err:
        print(f"HTTP {err.code}:\n{err.read().decode('utf-8', errors='replace')}", file=sys.stderr)
        return 1

    parsed = json.loads(body)
    if args.output_json:
        args.output_json.write_text(json.dumps(parsed, indent=2) + "\n")
    print(json.dumps(parsed, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
