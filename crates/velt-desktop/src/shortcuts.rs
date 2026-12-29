/// Turns a shortcut in the global-shortcut plugin's syntax (`Ctrl+Shift+Space`) into a portal
/// trigger: freedesktop modifier names and an XKB keysym (`CTRL+SHIFT+space`).
pub fn portal_trigger(shortcut: &str) -> String {
    shortcut
        .split('+')
        .map(str::trim)
        .map(|key| {
            let lower = key.to_ascii_lowercase();
            let keysym = match lower.as_str() {
                "control" | "ctrl" | "commandorcontrol" | "commandorctrl" | "cmdorctrl"
                | "cmdorcontrol" => "CTRL",
                "super" | "meta" | "cmd" | "command" => "LOGO",
                "alt" | "option" => "ALT",
                "shift" => "SHIFT",
                "space" => "space",
                "enter" | "return" => "Return",
                "backspace" => "BackSpace",
                "tab" => "Tab",
                "delete" => "Delete",
                "home" => "Home",
                "end" => "End",
                "pageup" => "Page_Up",
                "pagedown" => "Page_Down",
                "arrowup" | "up" => "Up",
                "arrowdown" | "down" => "Down",
                "arrowleft" | "left" => "Left",
                "arrowright" | "right" => "Right",
                "minus" => "minus",
                "equal" => "equal",
                "bracketleft" => "bracketleft",
                "bracketright" => "bracketright",
                "backslash" => "backslash",
                "semicolon" => "semicolon",
                "quote" => "apostrophe",
                "comma" => "comma",
                "period" => "period",
                "slash" => "slash",
                "backquote" => "grave",
                _ => {
                    // Letters are lowercase keysyms; `KeyA` and `Digit1` are plugin spellings.
                    let bare = lower
                        .strip_prefix("key")
                        .or_else(|| lower.strip_prefix("digit"))
                        .filter(|rest| rest.len() == 1)
                        .unwrap_or(&lower);
                    return if bare.len() == 1 {
                        bare.to_owned()
                    } else {
                        // Function keys and anything else keep their spelling (`F8`).
                        key.to_owned()
                    };
                }
            };
            keysym.to_owned()
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::portal_trigger;

    #[test]
    fn default_shortcut_maps_to_portal_trigger() {
        assert_eq!(
            portal_trigger(velt_core::config::DEFAULT_SHORTCUT),
            "CTRL+SHIFT+space"
        );
    }

    #[test]
    fn recorded_shortcuts_map_to_keysyms() {
        assert_eq!(portal_trigger("Ctrl+Alt+Space"), "CTRL+ALT+space");
        assert_eq!(portal_trigger("Super+K"), "LOGO+k");
        assert_eq!(portal_trigger("Ctrl+Shift+KeyK"), "CTRL+SHIFT+k");
        assert_eq!(portal_trigger("Alt+Digit1"), "ALT+1");
        assert_eq!(portal_trigger("Alt+F2"), "ALT+F2");
        assert_eq!(portal_trigger("Ctrl+Comma"), "CTRL+comma");
        assert_eq!(portal_trigger("Ctrl+Shift+ArrowUp"), "CTRL+SHIFT+Up");
        assert_eq!(portal_trigger("Super+Enter"), "LOGO+Return");
        assert_eq!(portal_trigger("CommandOrControl+Backquote"), "CTRL+grave");
    }
}
