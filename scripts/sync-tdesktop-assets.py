"""Sync official Telegram Desktop v7.5.1 icon masks and wallpaper pattern into assets/."""

from pathlib import Path
from PIL import Image, ImageOps

import emoji_codegen


ROOT = Path(__file__).resolve().parents[1]
TDESKTOP = ROOT.parent / "tdesktop-original" / "Telegram"
ICONS_OUT = ROOT / "assets" / "icons"
WALLPAPER_OUT = ROOT / "assets" / "wallpaper"
FONTS_OUT = ROOT / "assets" / "fonts"
EMOJI_OUT = ROOT / "assets" / "emoji"
SOUNDS_OUT = ROOT / "assets" / "sounds"

PNG_ICONS: list[tuple[str, str, str | None]] = [
    ("send", "Resources/icons/chat/input_send@3x.png", None),
    ("save", "Resources/icons/chat/input_save@3x.png", None),
    ("attach", "Resources/icons/chat/input_attach@3x.png", None),
    ("emoji", "Resources/icons/menu/emoji@3x.png", None),
    ("menu", "Resources/icons/dialogs/dialogs_menu@3x.png", None),
    ("search", "Resources/icons/top_bar_search@3x.png", None),
    ("search_mini", "Resources/icons/menu/search@3x.png", None),
    ("info_panel", "Resources/icons/top_bar_profile@3x.png", None),
    ("more", "lib_ui/icons/title_menu_dots@3x.png", None),
    ("back", "Resources/icons/info/info_back@3x.png", None),
    ("close", "Resources/icons/info/info_close@3x.png", None),
    ("small_close", "lib_ui/icons/simple_close@3x.png", None),
    ("dialog_sent", "Resources/icons/dialogs/dialogs_sent@3x.png", None),
    ("dialog_received", "Resources/icons/dialogs/dialogs_received@3x.png", None),
    ("dialog_pinned", "Resources/icons/dialogs/dialogs_pinned@3x.png", None),
    ("dialog_chat", "Resources/icons/dialogs/dialogs_chat@3x.png", None),
    ("dialog_channel", "Resources/icons/dialogs/dialogs_channel@3x.png", None),
    ("input_bot_command", "Resources/icons/chat/input_bot_command@3x.png", None),
    ("input_bot_keyboard", "Resources/icons/chat/input_bot_keyboard@3x.png", None),
    ("input_bot_keyboard_hide", "Resources/icons/chat/input_bot_keyboard_hide@3x.png", None),
    ("inline_button_copy", "Resources/icons/inline_button_copy@3x.png", None),
    ("inline_button_url", "Resources/icons/inline_button_url@3x.png", None),
    ("call_answer", "Resources/icons/calls/call_answer@3x.png", None),
    ("call_camera_active", "Resources/icons/calls/call_camera_active@3x.png", None),
    ("call_arrow_in", "Resources/icons/calls/call_arrow_in@3x.png", None),
    ("call_arrow_out", "Resources/icons/calls/call_arrow_out@3x.png", None),
    ("dialog_bot", "Resources/icons/dialogs/dialogs_bot@3x.png", None),
    ("dialog_verified_star", "Resources/icons/dialogs/dialogs_verified_star@3x.png", None),
    ("dialog_verified_check", "Resources/icons/dialogs/dialogs_verified_check@3x.png", None),
    ("dialog_premium", "Resources/icons/dialogs/dialogs_premium@3x.png", None),
    ("profile_verified_star", "Resources/icons/profile_verified_star@3x.png", None),
    ("profile_verified_check", "Resources/icons/profile_verified_check@3x.png", None),
    ("profile_premium", "Resources/icons/profile_premium@3x.png", None),
        ("player_play_big", "Resources/icons/player/player_play_big@3x.png", None),
    ("player_settings", "Resources/icons/player/player_settings@3x.png", None),
    ("player_pause_big", "Resources/icons/player/player_pause_big@3x.png", None),
    ("player_volume_off", "Resources/icons/player/player_volume_off@3x.png", None),
    ("player_volume_small", "Resources/icons/player/player_volume_small@3x.png", None),
    ("player_volume_on", "Resources/icons/player/player_volume_on@3x.png", None),
    ("player_fullscreen", "Resources/icons/player/player_fullscreen@3x.png", None),
    ("player_minimize", "Resources/icons/player/player_minimize@3x.png", None),
    ("dialog_calendar", "Resources/icons/dialogs/dialogs_calendar@3x.png", None),
    ("dialog_search_from", "Resources/icons/dialogs/dialogs_search_from@3x.png", None),
    ("history_sent", "Resources/icons/history_sent@3x.png", None),
    ("history_received", "Resources/icons/history_received@3x.png", None),
    ("history_pin", "Resources/icons/history_pin@3x.png", None),
    ("history_views", "Resources/icons/history_views@3x.png", None),
    ("history_down", "Resources/icons/history_down_arrow@3x.png", None),
    ("history_up", "Resources/icons/history_down_arrow@3x.png", "flip_y"),
    ("history_file_doc", "Resources/icons/history_file_document@3x.png", None),
    ("history_file_download", "Resources/icons/history_file_download@3x.png", None),
    ("history_file_play", "Resources/icons/history_file_play@3x.png", None),
    ("pinned_show_all", "Resources/icons/pinned_show_all@3x.png", None),
    ("bubble_tail_left", "Resources/icons/bubble_tail@3x.png", None),
    ("bubble_tail_right", "Resources/icons/bubble_tail@3x.png", "flip_x"),
    ("intro_plane", "Resources/icons/intro_qr_plane@3x.png", None),
    ("archive_userpic", "Resources/icons/archive_userpic@3x.png", None),
    ("menu_profile", "Resources/icons/menu/profile@3x.png", None),
    ("menu_contacts", "Resources/icons/menu/name_show@3x.png", None),
    ("menu_channel", "Resources/icons/menu/channel@3x.png", None),
    ("menu_logout", "Resources/icons/menu/leave@3x.png", None),
    ("menu_saved_messages", "Resources/icons/menu/saved_messages@3x.png", None),
    ("menu_archive", "Resources/icons/menu/archive_open@3x.png", None),
    ("menu_settings", "Resources/icons/menu/settings@3x.png", None),
    ("menu_night_mode", "Resources/icons/menu/night_mode@3x.png", None),
    ("menu_chat_bubble", "Resources/icons/menu/chat_bubble@3x.png", None),
    ("menu_notifications", "Resources/icons/menu/info_notifications@3x.png", None),
    ("menu_mute", "Resources/icons/menu/mute@3x.png", None),
    ("menu_lock", "Resources/icons/menu/lock@3x.png", None),
    ("menu_folders", "Resources/icons/menu/show_in_folder@3x.png", None),
    ("menu_storage", "Resources/icons/menu/storage@3x.png", None),
    ("menu_power_usage", "Resources/icons/menu/power_usage@3x.png", None),
    ("menu_devices", "Resources/icons/menu/devices@3x.png", None),
    ("menu_phone", "Resources/icons/menu/phone@3x.png", None),
    ("menu_info", "Resources/icons/menu/info@3x.png", None),
    ("menu_username", "Resources/icons/menu/payment_email@3x.png", None),
    ("menu_link", "Resources/icons/menu/links_profile@3x.png", None),
    ("menu_edit", "Resources/icons/menu/edit@3x.png", None),
    ("menu_photo_set", "Resources/icons/menu/photo_set@3x.png", None),
    ("menu_block", "Resources/icons/menu/block@3x.png", None),
    ("menu_groups", "Resources/icons/menu/groups@3x.png", None),
    ("media_next", "Resources/icons/mediaview/next@3x.png", None),
    ("media_prev", "Resources/icons/mediaview/next@3x.png", "flip_x"),
    ("viewer_minimize", "Resources/icons/mediaview/title_viewer_button_minimize@3x.png", None),
    ("viewer_maximize", "Resources/icons/mediaview/title_viewer_button_maximize@3x.png", None),
    ("viewer_restore", "Resources/icons/mediaview/title_viewer_button_restore@3x.png", None),
    ("viewer_close", "Resources/icons/mediaview/title_viewer_button_close@3x.png", None),
    ("media_rotate", "Resources/icons/mediaview/rotate@3x.png", None),
    ("media_download", "Resources/icons/mediaview/download@3x.png", None),
    ("title_minimize", "lib_ui/icons/title_button_minimize@3x.png", None),
    ("title_maximize", "lib_ui/icons/title_button_maximize@3x.png", None),
    ("title_restore", "lib_ui/icons/title_button_restore@3x.png", None),
    ("title_close", "lib_ui/icons/title_button_close@3x.png", None),
    ("emoji_recent", "Resources/icons/emoji/emoji_recent@3x.png", None),
    ("emoji_people", "Resources/icons/emoji/emoji_smile@3x.png", None),
    ("emoji_nature", "Resources/icons/emoji/emoji_nature@3x.png", None),
    ("emoji_food", "Resources/icons/emoji/emoji_food@3x.png", None),
    ("emoji_activity", "Resources/icons/emoji/emoji_activities@3x.png", None),
    ("emoji_travel", "Resources/icons/emoji/emoji_travel@3x.png", None),
    ("emoji_objects", "Resources/icons/emoji/emoji_objects@3x.png", None),
    ("emoji_symbols", "Resources/icons/emoji/emoji_love@3x.png", None),
]

# Telegram Desktop renders all interface text with its bundled Open Sans (lib_ui/fonts).
FONTS: list[str] = [
    "OpenSans-Regular.ttf",
    "OpenSans-SemiBold.ttf",
    "OpenSans-Italic.ttf",
    "OpenSans-SemiBoldItalic.ttf",
]

SVG_ICONS: list[tuple[str, str]] = [
    ("folder_all", "Resources/icons/folders/svg/folders_all.svg"),
    ("folder_custom", "Resources/icons/folders/svg/folders_custom.svg"),
    ("folder_private", "Resources/icons/folders/svg/folders_private.svg"),
    ("folder_group", "Resources/icons/folders/svg/folders_group.svg"),
    ("folder_channels", "Resources/icons/folders/svg/folders_channels.svg"),
    ("folder_bots", "Resources/icons/folders/svg/folders_bots.svg"),
    ("folder_unread", "Resources/icons/folders/svg/folders_unread.svg"),
    ("folder_unmuted", "Resources/icons/folders/svg/folders_unmuted.svg"),
    ("folder_cat", "Resources/icons/folders/svg/folders_cat.svg"),
    ("folder_favorite", "Resources/icons/folders/svg/folders_favorite.svg"),
    ("folder_love", "Resources/icons/folders/svg/folders_love.svg"),
    ("folder_work", "Resources/icons/folders/svg/folders_work.svg"),
    ("folder_study", "Resources/icons/folders/svg/folders_study.svg"),
    ("folder_game", "Resources/icons/folders/svg/folders_game.svg"),
    ("folder_crown", "Resources/icons/folders/svg/folders_crown.svg"),
    ("folder_edit", "Resources/icons/folders/svg/folders_edit.svg"),
]


def extract_alpha_mask(path: Path, transform: str | None) -> Image.Image:
    """Convert a Telegram Desktop icon mask PNG into an 8-bit grayscale alpha mask."""
    image = Image.open(path)
    if image.mode == "RGBA":
        r, _, _, a = image.split()
        # Telegram Desktop stores icon masks as white-on-black RGB (with opaque alpha)
        # or white-on-transparent RGBA. Combine both channels cleanly.
        a_min, _ = a.getextrema()
        if a_min < 255:
            mask = Image.new("L", image.size)
            mask.putdata(
                [round(rv * av / 255) for rv, av in zip(r.getdata(), a.getdata())]
            )
        else:
            mask = r
    else:
        mask = image.convert("L")
    if transform == "flip_x":
        mask = ImageOps.mirror(mask)
    elif transform == "flip_y":
        mask = ImageOps.flip(mask)
    return mask


def main() -> None:
    ICONS_OUT.mkdir(parents=True, exist_ok=True)
    WALLPAPER_OUT.mkdir(parents=True, exist_ok=True)
    FONTS_OUT.mkdir(parents=True, exist_ok=True)

    (ICONS_OUT / "dino.svg").write_bytes((TDESKTOP / "Resources/icons/settings/dino.svg").read_bytes())
    total_bytes = 0
    for name, rel, transform in PNG_ICONS:
        src = TDESKTOP / rel
        if not src.exists():
            raise FileNotFoundError(f"Missing upstream icon: {src}")
        mask = extract_alpha_mask(src, transform)
        dst = ICONS_OUT / f"{name}.png"
        mask.save(dst, format="PNG", optimize=True)
        total_bytes += dst.stat().st_size

    for name, rel in SVG_ICONS:
        src = TDESKTOP / rel
        if not src.exists():
            raise FileNotFoundError(f"Missing upstream SVG icon: {src}")
        svg = src.read_text(encoding="utf-8")
        svg = svg.replace('fill="#FFFFFF"', 'fill="currentColor"').replace(
            'fill="#ffffff"', 'fill="currentColor"'
        )
        dst = ICONS_OUT / f"{name}.svg"
        dst.write_text(svg, encoding="utf-8", newline="\n")
        total_bytes += dst.stat().st_size

    for name in FONTS:
        src = TDESKTOP / "lib_ui" / "fonts" / name
        if not src.exists():
            raise FileNotFoundError(f"Missing upstream font: {src}")
        dst = FONTS_OUT / name
        dst.write_bytes(src.read_bytes())
        total_bytes += dst.stat().st_size

    # Window::Notifications::System::lookupSoundBytes: the default alert sound.
    SOUNDS_OUT.mkdir(parents=True, exist_ok=True)
    sound_dst = SOUNDS_OUT / "msg_incoming.mp3"
    sound_dst.write_bytes((TDESKTOP / "Resources/sounds/msg_incoming.mp3").read_bytes())
    total_bytes += sound_dst.stat().st_size

    bg_pattern_src = TDESKTOP / "Resources/art/bg_thumbnail.png"
    bg_pattern = Image.open(bg_pattern_src).convert("RGBA").getchannel("A")
    bg_pattern_dst = WALLPAPER_OUT / "default-pattern-mask.png"
    bg_pattern.save(bg_pattern_dst, format="PNG", optimize=True)
    total_bytes += bg_pattern_dst.stat().st_size

    # Built-in Apple-style emoji sprites (lib_ui/emoji_config.cpp: 32 x 16 tiles of 72 px)
    # plus the codegen tile order from lib_ui/emoji.txt.
    EMOJI_OUT.mkdir(parents=True, exist_ok=True)
    emoji_count, sprite_count = emoji_codegen.write(
        TDESKTOP / "lib_ui" / "emoji.txt", EMOJI_OUT / "emoji.txt"
    )
    for index in range(1, sprite_count + 1):
        src = TDESKTOP / "Resources" / "emoji" / f"emoji_{index}.webp"
        if not src.exists():
            raise FileNotFoundError(f"Missing upstream emoji sprite: {src}")
        width, height = Image.open(src).size
        rows = min(
            emoji_codegen.ROWS_PER_SPRITE,
            -(-(emoji_count - (index - 1) * 512) // emoji_codegen.IMAGES_PER_ROW),
        )
        if (width, height) != (32 * 72, rows * 72):
            raise ValueError(f"{src.name} is {width}x{height}, expected {32 * 72}x{rows * 72}")
        dst = EMOJI_OUT / src.name
        dst.write_bytes(src.read_bytes())
        total_bytes += dst.stat().st_size
    total_bytes += (EMOJI_OUT / "emoji.txt").stat().st_size
    shortcode_count = emoji_codegen.write_shortcodes(
        TDESKTOP / "lib_ui" / "emoji_suggestions" / "emoji_autocomplete.json",
        EMOJI_OUT / "shortcodes.txt",
    )
    total_bytes += (EMOJI_OUT / "shortcodes.txt").stat().st_size

    print(
        f"Synced {emoji_count} emoji in {sprite_count} sprites, {shortcode_count} shortcodes, {len(PNG_ICONS)} PNG icon masks, {len(SVG_ICONS)} SVG icons, "
        f"{len(FONTS)} fonts, and default wallpaper pattern ({total_bytes / 1024:.1f} KiB total)."
    )


if __name__ == "__main__":
    main()
