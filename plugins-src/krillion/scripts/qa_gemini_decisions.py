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
    "waves_visibly_move": {
        "type": "noul",
        "instructions": (
            "Comparing the sequential 0m surface frames (Frame 0, Frame 1, Frame 2, and Frame 4), "
            "do the ocean surface waves, curling crests, and spray droplets visibly shift position and shape between frames?"
        ),
        "criteria": {
            "true_description": "Wave ridges, curling crests, and surface phase clearly shift across frames.",
            "false_description": "Waves look frozen, identical, or barely changed across frames.",
        },
    },
    "waves_feel_detailed_and_stylized": {
        "type": "noul",
        "instructions": (
            "Do the ocean surface waves look like intentional multi-layered woodblock/Obra Dinn cinema art "
            "rather than a single plain thin sine line?"
        ),
    },
    "squid_wiggles_and_changes_pose": {
        "type": "noul",
        "instructions": (
            "Across the sequential idle and plunge frames (Frames 0, 1, 2, 4, 5), does the baby squid clearly "
            "wiggle and change silhouette (mantle puffing wide vs stretching sleek torpedo, tentacles blooming wide "
            "vs whipping left/right vs streaming up, body tilting, bubbles/ink puffs)?"
        ),
    },
    "squid_dives_visibly_downward_in_plunge": {
        "type": "noul",
        "instructions": (
            "Comparing Frame 4 (plunge cel 1/8) and Frame 5 (plunge cel 4/8), does the squid clearly convey "
            "energetic downward plunging motion (vertical displacement, speed-lines rushing up, depth counter advancing, "
            "rising bubbles, scrolling wildlife)?"
        ),
    },
    "squid_stays_underwater_at_surface": {
        "type": "noul",
        "instructions": (
            "In the 0m surface frames (Frames 0, 1, 2, 3), do the squid's body and tentacles stay cleanly underwater "
            "below the ocean waves rather than poking awkwardly into the white sky?"
        ),
    },
    "water_texture_and_wildlife_rich": {
        "type": "noul",
        "instructions": (
            "Across all depth zones, does the water show rich greyscale/1-bit woodblock etching detail "
            "(8x8 Bayer stipple, sunbeams, horizontal current ribbons, darting fish schools, leafy kelp, "
            "pulsing jellyfish, manta ray, glowing-lure anglerfish, and trench walls with vents)?"
        ),
    },
    "abyss_anglerfish_and_dark_card_legible": {
        "type": "noul",
        "instructions": (
            "In Frame 7 (5,016m Abyssal Zone 1-bit fast cel), are the inverted black depth card, white squid, "
            "white-linework glowing anglerfish, and right-hand sounding ruler crisp, legible, and visually striking?"
        ),
    },
    "hadal_trench_canyon_looks_natural": {
        "type": "noul",
        "instructions": (
            "In Frame 8 (6,800m Hadal Trench), do the trench canyon walls, hydrothermal vent puffs, background stipple, "
            "and diving squid look cohesive and well-composed rather than awkward or flat?"
        ),
    },
    "inline_keyboard_layout_clean": {
        "type": "noul",
        "instructions": (
            "In Frame 3 (inline keyboard open), do the search bar, status banner, ocean viewport, prompt card, "
            "and on-screen keyboard all fit cleanly with balanced spacing and legible keys?"
        ),
    },
    "zero_text_overlap_or_border_clipping": {
        "type": "noul",
        "instructions": (
            "Across all 9 frames, are all text labels (header, odometer card, 0m/500m/1000m/4500m/6500m ruler marks, "
            "prompt cards, footer buttons) completely free of overlapping strokes, cut-off text, or border collisions?"
        ),
    },
    "eink_art_direction_match": {
        "type": "choice",
        "instructions": "Which aesthetic best describes the Krillion ocean viewport across these frames?",
        "criteria": {
            "obra_dinn_woodblock": "Crisp intentional Obra Dinn / woodblock etching suited to low-FPS E-Ink display.",
            "basic_wireframe": "Plain minimalist geometric shapes with little visual richness.",
            "muddy_blur": "Low-contrast greyscale blur that would smear on E-Ink.",
            "broken_glitchy": "Visually broken, misaligned, or unreadable UI.",
        },
    },
    "biggest_remaining_weakness": {
        "type": "choice",
        "instructions": "Identify the single biggest remaining visual or UX weakness across all 9 frames, if any.",
        "criteria": {
            "none_ship_ready": "No significant flaws remain; ready to ship to E-Ink hardware.",
            "waves_too_subtle": "Surface waves still look too flat, sparse, or static across frames.",
            "squid_motion_or_placement": "Squid wiggle is too subtle or tentacles still touch/cross the surface waves.",
            "hadal_trench_too_geometric_or_dark": "Hadal trench (Frame 8) cliffs look too angular/plain or background is too solid black.",
            "ruler_or_card_layout_issue": "Ruler labels, odometer card, or prompt cards have crowding, overlap, or visual artifacts.",
            "wildlife_too_small_or_cluttered": "Sea creatures (fish, kelp, jellyfish, anglerfish) are hard to read or visually cluttered.",
        },
    },
    "overall_animation_ui_quality": {
        "type": "score",
        "instructions": (
            "Rate the overall visual craft, intentional low-FPS E-Ink animation energy, and UI polish "
            "of the Krillion ocean dive interface."
        ),
        "criteria": [
            "0: Unacceptable or broken layout/rendering",
            "1: Functional but static, plain, or rough",
            "2: Good E-Ink game UI with noticeable polish opportunities",
            "3: Strong stylized Obra Dinn / woodblock E-Ink showcase with only tiny tweaks left",
            "4: Exceptional museum-grade E-Ink art and animation, ready to ship",
        ],
    },
}


def build_payload(preview_dir: Path, model: str) -> dict:
    frames = [
        ("krillion_00_surface_idle0.png", "Frame 0: 0m Sunlight Zone settled 4-tone woodblock"),
        ("krillion_01_surface_idle1_fast.png", "Frame 1: 0m idle cel 1 (1-bit Fast DU flipbook)"),
        ("krillion_02_surface_idle2_fast.png", "Frame 2: 0m idle cel 2 (1-bit Fast DU jet kick)"),
        ("krillion_03_surface_inline_kb.png", "Frame 3: 0m with inline keyboard open"),
        ("krillion_04_plunge_cel1_anticipation.png", "Frame 4: Plunge cel 1/8 anticipation burst"),
        ("krillion_05_plunge_cel4_fast.png", "Frame 5: Plunge cel 4/8 mid-dive with speed lines"),
        ("krillion_06_twilight_settle.png", "Frame 6: 1,000m Twilight Zone 4-tone settle"),
        ("krillion_07_abyss_angler_fast.png", "Frame 7: 5,016m Abyssal Zone 1-bit fast cel with anglerfish"),
        ("krillion_08_hadal_trench_settle.png", "Frame 8: 6,800m Hadal Trench 4-tone settle"),
    ]
    inputs = [
        {
            "type": "text",
            "text": (
                "You are strictly QA-ing a Kindle Paperwhite E-Ink reverse-trivia game (Krillion) that uses "
                "intentional low-FPS Obra Dinn / woodblock etching animation (1-bit DU fast flipbook cels "
                "plus 4-tone GLR16 settle frames). Be critical and precise when inspecting all 9 sequential screenshots."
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
        inputs.append(
            {
                "type": "image",
                "data": b64,
                "mime_type": "image/png",
            }
        )
    if missing:
        raise FileNotFoundError(f"Missing preview frames: {', '.join(missing)}")
    return {
        "model": model,
        "input": inputs,
        "questions": QA_QUESTIONS,
    }


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Run Gemini Decisions API (gemini-decision-2) multimodal QA on Krillion UI and animation frames."
    )
    parser.add_argument("--preview-dir", type=Path, required=True)
    parser.add_argument("--model", default=DEFAULT_MODEL)
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--output-json", type=Path, default=None)
    args = parser.parse_args()

    payload = build_payload(args.preview_dir, args.model)
    encoded = json.dumps(payload).encode("utf-8")
    if args.dry_run:
        img_count = sum(1 for item in payload["input"] if item.get("type") == "image")
        print(
            json.dumps(
                {
                    "endpoint": DECISIONS_ENDPOINT,
                    "model": args.model,
                    "images": img_count,
                    "questions": list(payload["questions"].keys()),
                    "payload_bytes": len(encoded),
                },
                indent=2,
            )
        )
        return 0

    api_key = os.environ.get("GEMINI_API_KEY") or os.environ.get("GOOGLE_API_KEY")
    if not api_key:
        print(
            "ERROR: GEMINI_API_KEY (or GOOGLE_API_KEY) is not set in the environment.",
            file=sys.stderr,
        )
        return 2

    req = urllib.request.Request(
        DECISIONS_ENDPOINT,
        data=encoded,
        headers={
            "x-goog-api-key": api_key,
            "Content-Type": "application/json",
        },
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=60) as resp:
            body = resp.read().decode("utf-8")
    except urllib.error.HTTPError as err:
        err_body = err.read().decode("utf-8", errors="replace")
        print(f"HTTP {err.code} from {DECISIONS_ENDPOINT}:\n{err_body}", file=sys.stderr)
        return 1

    parsed = json.loads(body)
    if args.output_json:
        args.output_json.write_text(json.dumps(parsed, indent=2) + "\n")
    print(json.dumps(parsed, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
