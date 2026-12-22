/**
 * Adaptive multi-controller input & glyph engine for Big Picture mode.
 *
 * Detects the connected controller family (PlayStation, Xbox, Nintendo Switch,
 * Steam Deck, Generic DirectInput, or Keyboard), adapts button mappings
 * (including Nintendo East-confirm and raw DirectInput PlayStation / POV-hat
 * axes), and provides authentic on-screen button glyph metadata that updates
 * live whenever the user switches devices.
 */

export type ControllerFamily = "xbox" | "playstation" | "nintendo" | "steam" | "generic" | "keyboard";

export type GamepadAction =
  | "up"
  | "down"
  | "left"
  | "right"
  | "confirm"
  | "back"
  | "secondary"
  | "favorite"
  | "prevTab"
  | "nextTab"
  | "pagePrev"
  | "pageNext"
  | "menu"
  | "exit";

export interface GlyphInfo {
  label: string;
  /** Visual shape / accent class for CSS styling. */
  tone: "confirm" | "back" | "secondary" | "favorite" | "shoulder" | "key" | "neutral";
  shape: "circle" | "pill" | "key";
}

export interface ActiveController {
  family: ControllerFamily;
  name: string;
  connected: boolean;
}

/** Detect controller family and friendly display name from the Web Gamepad ID string. */
export function detectController(id: string): { family: ControllerFamily; name: string } {
  const lower = id.toLowerCase();

  // Valve / Steam Deck
  if (lower.includes("28de") || lower.includes("steam") || lower.includes("valve") || lower.includes("neptune")) {
    return { family: "steam", name: lower.includes("deck") || lower.includes("neptune") ? "Steam Deck" : "Steam Controller" };
  }

  // PlayStation (Sony VID 054c, DualSense, DualShock, PS3/4/5)
  if (
    lower.includes("054c") ||
    lower.includes("dualsense") ||
    lower.includes("dualshock") ||
    lower.includes("playstation") ||
    lower.includes("wireless controller") ||
    lower.includes("ps5") ||
    lower.includes("ps4") ||
    lower.includes("ps3")
  ) {
    if (lower.includes("dualsense edge")) return { family: "playstation", name: "DualSense Edge" };
    if (lower.includes("dualsense") || lower.includes("0ce6") || lower.includes("0df2")) {
      return { family: "playstation", name: "DualSense" };
    }
    if (lower.includes("dualshock") || lower.includes("09cc") || lower.includes("05c4")) {
      return { family: "playstation", name: "DualShock 4" };
    }
    return { family: "playstation", name: "PlayStation Controller" };
  }

  // Nintendo (VID 057e, Switch Pro, Joy-Con, Horipad)
  if (
    lower.includes("057e") ||
    lower.includes("nintendo") ||
    lower.includes("pro controller") ||
    lower.includes("joy-con") ||
    lower.includes("switch") ||
    lower.includes("horipad")
  ) {
    if (lower.includes("joy-con")) return { family: "nintendo", name: "Joy-Con" };
    if (lower.includes("pro controller")) return { family: "nintendo", name: "Switch Pro" };
    return { family: "nintendo", name: "Nintendo Controller" };
  }

  // Xbox / XInput (Microsoft VID 045e, 8BitDo XInput, GameSir, GuliKit, ROG Ally, Legion Go)
  if (
    lower.includes("045e") ||
    lower.includes("xbox") ||
    lower.includes("xinput") ||
    lower.includes("360") ||
    lower.includes("8bitdo") ||
    lower.includes("gamesir") ||
    lower.includes("gulikit") ||
    lower.includes("wolverine") ||
    lower.includes("rog ally") ||
    lower.includes("legion go")
  ) {
    if (lower.includes("elite")) return { family: "xbox", name: "Xbox Elite" };
    if (lower.includes("8bitdo")) return { family: "xbox", name: "8BitDo Controller" };
    if (lower.includes("gamesir")) return { family: "xbox", name: "GameSir Controller" };
    return { family: "xbox", name: "Xbox Controller" };
  }

  // Fallback generic USB/Bluetooth controller
  const cleaned = id
    .replace(/\(.*?\)/g, "")
    .replace(/\s+/g, " ")
    .trim();
  return { family: "generic", name: cleaned ? cleaned.slice(0, 26) : "Controller" };
}

/** Button glyph labels and visual tones per controller family. */
const GLYPHS: Record<ControllerFamily, Record<Exclude<GamepadAction, "up" | "down" | "left" | "right">, GlyphInfo>> = {
  xbox: {
    confirm: { label: "A", tone: "confirm", shape: "circle" },
    back: { label: "B", tone: "back", shape: "circle" },
    secondary: { label: "X", tone: "secondary", shape: "circle" },
    favorite: { label: "Y", tone: "favorite", shape: "circle" },
    prevTab: { label: "LB", tone: "shoulder", shape: "pill" },
    nextTab: { label: "RB", tone: "shoulder", shape: "pill" },
    pagePrev: { label: "LT", tone: "shoulder", shape: "pill" },
    pageNext: { label: "RT", tone: "shoulder", shape: "pill" },
    menu: { label: "☰", tone: "neutral", shape: "pill" },
    exit: { label: "View", tone: "neutral", shape: "pill" },
  },
  playstation: {
    confirm: { label: "✕", tone: "confirm", shape: "circle" },
    back: { label: "○", tone: "back", shape: "circle" },
    secondary: { label: "□", tone: "secondary", shape: "circle" },
    favorite: { label: "△", tone: "favorite", shape: "circle" },
    prevTab: { label: "L1", tone: "shoulder", shape: "pill" },
    nextTab: { label: "R1", tone: "shoulder", shape: "pill" },
    pagePrev: { label: "L2", tone: "shoulder", shape: "pill" },
    pageNext: { label: "R2", tone: "shoulder", shape: "pill" },
    menu: { label: "Options", tone: "neutral", shape: "pill" },
    exit: { label: "Share", tone: "neutral", shape: "pill" },
  },
  nintendo: {
    confirm: { label: "A", tone: "confirm", shape: "circle" },
    back: { label: "B", tone: "back", shape: "circle" },
    secondary: { label: "Y", tone: "secondary", shape: "circle" },
    favorite: { label: "X", tone: "favorite", shape: "circle" },
    prevTab: { label: "L", tone: "shoulder", shape: "pill" },
    nextTab: { label: "R", tone: "shoulder", shape: "pill" },
    pagePrev: { label: "ZL", tone: "shoulder", shape: "pill" },
    pageNext: { label: "ZR", tone: "shoulder", shape: "pill" },
    menu: { label: "+", tone: "neutral", shape: "pill" },
    exit: { label: "−", tone: "neutral", shape: "pill" },
  },
  steam: {
    confirm: { label: "A", tone: "neutral", shape: "circle" },
    back: { label: "B", tone: "neutral", shape: "circle" },
    secondary: { label: "X", tone: "neutral", shape: "circle" },
    favorite: { label: "Y", tone: "neutral", shape: "circle" },
    prevTab: { label: "L1", tone: "shoulder", shape: "pill" },
    nextTab: { label: "R1", tone: "shoulder", shape: "pill" },
    pagePrev: { label: "L2", tone: "shoulder", shape: "pill" },
    pageNext: { label: "R2", tone: "shoulder", shape: "pill" },
    menu: { label: "☰", tone: "neutral", shape: "pill" },
    exit: { label: "View", tone: "neutral", shape: "pill" },
  },
  generic: {
    confirm: { label: "A", tone: "neutral", shape: "circle" },
    back: { label: "B", tone: "neutral", shape: "circle" },
    secondary: { label: "X", tone: "neutral", shape: "circle" },
    favorite: { label: "Y", tone: "neutral", shape: "circle" },
    prevTab: { label: "L1", tone: "shoulder", shape: "pill" },
    nextTab: { label: "R1", tone: "shoulder", shape: "pill" },
    pagePrev: { label: "L2", tone: "shoulder", shape: "pill" },
    pageNext: { label: "R2", tone: "shoulder", shape: "pill" },
    menu: { label: "Start", tone: "neutral", shape: "pill" },
    exit: { label: "Select", tone: "neutral", shape: "pill" },
  },
  keyboard: {
    confirm: { label: "Enter", tone: "key", shape: "key" },
    back: { label: "Esc", tone: "key", shape: "key" },
    secondary: { label: "X", tone: "key", shape: "key" },
    favorite: { label: "F", tone: "key", shape: "key" },
    prevTab: { label: "Q", tone: "key", shape: "key" },
    nextTab: { label: "E", tone: "key", shape: "key" },
    pagePrev: { label: "PgUp", tone: "key", shape: "key" },
    pageNext: { label: "PgDn", tone: "key", shape: "key" },
    menu: { label: "I", tone: "key", shape: "key" },
    exit: { label: "Esc", tone: "key", shape: "key" },
  },
};

export function glyphFor(
  family: ControllerFamily,
  action: Exclude<GamepadAction, "up" | "down" | "left" | "right">,
): GlyphInfo {
  return GLYPHS[family][action];
}

function isPressed(pad: Gamepad, idx: number, threshold = 0.5): boolean {
  const b = pad.buttons[idx];
  return !!b && (b.pressed || b.value >= threshold);
}

/** Decode standard HID 8-way POV hat axis (`axes[9]`) used by raw DirectInput controllers. */
function readPovHat(value: number | undefined): GamepadAction | null {
  if (value == null || value > 1.05 || value < -1.05) return null;
  // Standard Chromium HID hat encoding:
  // Up = -1.0, UpRight = -0.71, Right = -0.43, DownRight = -0.14,
  // Down = 0.14, DownLeft = 0.43, Left = 0.71, UpLeft = 1.0
  if (Math.abs(value - -1.0) < 0.15) return "up";
  if (Math.abs(value - -0.43) < 0.15) return "right";
  if (Math.abs(value - 0.14) < 0.15) return "down";
  if (Math.abs(value - 0.71) < 0.15) return "left";
  return null;
}

/**
 * Read the highest-priority active action from a single Gamepad,
 * adapting button indices for Standard, Nintendo (East-confirm), and raw
 * DirectInput PlayStation / generic controllers.
 */
export function readGamepadAction(pad: Gamepad, family: ControllerFamily): GamepadAction | null {
  const standard = pad.mapping === "standard";

  if (!standard && family === "playstation") {
    // Raw DirectInput DualShock 4 / DualSense layout on Windows:
    // 0 = Square, 1 = Cross, 2 = Circle, 3 = Triangle, 4 = L1, 5 = R1, 6 = L2, 7 = R2
    if (isPressed(pad, 1)) return "confirm";
    if (isPressed(pad, 2)) return "back";
    if (isPressed(pad, 0)) return "secondary";
    if (isPressed(pad, 3)) return "favorite";
    if (isPressed(pad, 4)) return "prevTab";
    if (isPressed(pad, 5)) return "nextTab";
    if (isPressed(pad, 6, 0.45)) return "pagePrev";
    if (isPressed(pad, 7, 0.45)) return "pageNext";
  } else if (family === "nintendo") {
    // Nintendo physical layout: East (1) = A (Confirm), South (0) = B (Back), West (2) = Y, North (3) = X
    if (isPressed(pad, 1)) return "confirm";
    if (isPressed(pad, 0)) return "back";
    if (isPressed(pad, 2)) return "secondary";
    if (isPressed(pad, 3)) return "favorite";
    if (isPressed(pad, 4)) return "prevTab";
    if (isPressed(pad, 5)) return "nextTab";
    if (isPressed(pad, 6, 0.45)) return "pagePrev";
    if (isPressed(pad, 7, 0.45)) return "pageNext";
  } else {
    // Standard layout (Xbox, Steam Deck, Standard PlayStation, Standard Generic):
    // 0 = South (A / Cross), 1 = East (B / Circle), 2 = West (X / Square), 3 = North (Y / Triangle)
    if (isPressed(pad, 0)) return "confirm";
    if (isPressed(pad, 1)) return "back";
    if (isPressed(pad, 2)) return "secondary";
    if (isPressed(pad, 3)) return "favorite";
    if (isPressed(pad, 4)) return "prevTab";
    if (isPressed(pad, 5)) return "nextTab";
    if (isPressed(pad, 6, 0.45)) return "pagePrev";
    if (isPressed(pad, 7, 0.45)) return "pageNext";
  }

  // View / Share / Minus / Select (index 8) or Guide/PS/Home (index 16) exits Big Picture from anywhere.
  if (isPressed(pad, 8) || isPressed(pad, 16)) return "exit";

  // Start / Options / + sits at index 9 on standard and raw DirectInput layouts alike.
  if (isPressed(pad, 9)) return "menu";

  // Standard D-pad buttons (12..15)
  if (isPressed(pad, 12)) return "up";
  if (isPressed(pad, 13)) return "down";
  if (isPressed(pad, 14)) return "left";
  if (isPressed(pad, 15)) return "right";

  // Raw DirectInput POV hat switch on axes[9]
  if (!standard) {
    const hat = readPovHat(pad.axes[9]);
    if (hat) return hat;
  }

  // Left analog stick with radial deadzone
  const ax = pad.axes[0] ?? 0;
  const ay = pad.axes[1] ?? 0;
  if (Math.hypot(ax, ay) > 0.48) {
    if (Math.abs(ax) >= Math.abs(ay)) return ax < 0 ? "left" : "right";
    return ay < 0 ? "up" : "down";
  }

  return null;
}

/** Subtle non-blocking haptic pulse when launching a game (if the controller supports vibration). */
export function pulseHaptic(durationMs = 28, weak = 0.25, strong = 0.12) {
  try {
    const pads = navigator.getGamepads?.() ?? [];
    for (const pad of pads) {
      if (!pad?.connected) continue;
      const act = (pad as Gamepad & { vibrationActuator?: { playEffect?: (t: string, opts: object) => Promise<void> } })
        .vibrationActuator;
      if (act?.playEffect) {
        void act.playEffect("dual-rumble", {
          startDelay: 0,
          duration: durationMs,
          weakMagnitude: weak,
          strongMagnitude: strong,
        });
        break;
      }
    }
  } catch {
    // Ignore unsupported vibration implementations.
  }
}

export function isDirectional(action: GamepadAction): boolean {
  return action === "up" || action === "down" || action === "left" || action === "right" || action === "pagePrev" || action === "pageNext";
}
