use super::{Color, stdout_size};
use std::{env, io::IsTerminal, sync::LazyLock};

impl Color {
    pub fn stdout_logo(self) -> String {
        if !std::io::stdout().is_terminal()
            || stdout_size().is_some_and(|(columns, _)| (1..36).contains(&columns))
        {
            return String::new();
        }
        if self.0 && supports_truecolor() {
            RGB.clone()
        } else {
            render_braille(self)
        }
    }
}

fn supports_truecolor() -> bool {
    env::var("COLORTERM").is_ok_and(|value| {
        value.eq_ignore_ascii_case("truecolor") || value.eq_ignore_ascii_case("24bit")
    }) || env::var("TERM").is_ok_and(|term| term.ends_with("-direct"))
}

pub(crate) fn split_plain_header(report: &str) -> (String, &str) {
    if let Some(body) = LazyLock::get(&RGB).and_then(|logo| report.strip_prefix(logo)) {
        (render_braille(Color(false)), body)
    } else {
        (String::new(), report)
    }
}

fn render_braille(color: Color) -> String {
    let top = color.yellow(
        "        ⢀⣠⡴⠞⠛⠳⢦⣄⡀
    ⢀⣠⡴⠞⠋⠁     ⠈⠙⠳⢦⣄⡀
  ⣴⣞⡋⠁          ⢀⣠⡴⠞⣿
  ⣿⡈⠙⠳⢦⣄⡀   ⢀⣠⡴⠞⠋⢁⣠⡴⠟
  ⠈⠙⢳⣦⣄⡈⠙⠳⣶⠞⠋⢁⣠⡴⠞⠻⢧⣄⡀
  ⣴⣞⡋⠁⠈⠙⠳⢦⣿⡴⠞⠋⠁ ⢀⣠⡴⠞⣿",
    );
    let bottom = color.yellow(
        "  ⣿⡈⠙⠳⢦⣄⡀   ⢀⣠⡴⠞⠋⢁⣠⡴⠟
  ⠈⠙⢳⣦⣄⡈⠙⠳⣶⠞⠋⢁⣠⡴⠞⠻⢧⣄⡀
  ⣴⣞⡋⠁⠈⠙⠳⢦⣿⡴⠞⠋⠁ ⢀⣠⡴⠞⣿
  ⣿⡈⠙⠳⢦⣄⡀   ⢀⣠⡴⠞⠋⢁⣠⡴⠟
  ⠈⠙⠳⢦⣄⡈⠙⠳⣶⠞⠋⢁⣠⡴⠞⠋⠁
      ⠈⠙⠳⢦⣿⡴⠞⠋⠁",
    );
    format!("{top}  {}\n{bottom}\n\n", color.bold("Butter Stacks"))
}

static RGB: LazyLock<String> = LazyLock::new(|| {
    let gold = "\x1b[38;2;255;213;79m";
    let light = "\x1b[38;2;255;230;138m";
    let edge = "\x1b[38;2;255;213;79m\x1b[48;2;255;230;138m▀▀\x1b[0m";
    let reset = "\x1b[0m";
    let side = format!("{light}▀▀████{reset}{edge}{gold}█{reset}{edge}{light}████▀▀{reset}");
    let front = format!("{light}▀▀██{reset} {light}██▀▀{reset}");
    let layer = format!("{gold}▄█▄▄{reset}{front}{gold}▄▄██{reset}{edge}");
    let middle = format!("{light}██{reset}{edge}{gold}██▄▄▄▄▄██{reset}{edge}{light}████{reset}");
    format!(
        "         {gold}▄▄███▄▄{reset}
     {gold}▄▄███████████▄▄{reset}
  {gold}▄████████████████{reset}{edge}
  {light}██{reset}{edge}{gold}█████████{reset}{edge}{light}████{reset}
  {side}{gold}▄{reset}
  {layer}  \x1b[1mButter Stacks{reset}
  {middle}
  {side}{gold}▄{reset}
  {layer}
  {middle}
  {side}
      {front}

"
    )
});
