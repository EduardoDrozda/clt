//! Divisão da tela em regiões.
//!
//! ```text
//! ┌ cabeçalho ───────────────────────────────────────────┐
//! │ barra   │ abas                                       │
//! │ lateral │ régua                                      │
//! │         │ painel do terminal                         │
//! │         │ (uma linha em branco: o respiro)           │
//! │         │ barra de contexto                          │
//! │         │ ╭ área de entrada: uma caixa com ──────────╮ │
//! │         │ │ 1 ou mais linhas de texto                │ │
//! │         │ ╰──────────────────────────────────────────╯ │
//! ├ rodapé ──────────────────────────────────────────────┤
//! ```
//!
//! A área de entrada é uma caixa com borda: é o chat do CLT, e precisa ser
//! vista ao lado da caixa de entrada que o próprio agente desenha dentro do
//! terminal dele.
//!
//! O tamanho do PTY é calculado com a área de entrada em uma linha de texto.
//! Quando o rascunho precisa de mais linhas, a área de entrada cresce *sobre*
//! a parte de baixo do painel: os programas não são redimensionados a cada
//! linha digitada.

use ratatui::layout::Rect;

use crate::app::App;
use crate::terminal::TermSize;

/// Menor janela em que a interface é desenhada.
pub const MIN_WIDTH: u16 = 24;
pub const MIN_HEIGHT: u16 = 10;

/// Linhas da borda da área de entrada (em cima e embaixo).
pub const INPUT_FRAME_ROWS: u16 = 2;
/// Linha em branco entre o painel do terminal e a barra de contexto: separa
/// o que o programa desenha do que é do CLT.
pub const PANEL_GAP_ROWS: u16 = 1;
/// Linhas fixas da moldura: cabeçalho, abas, régua, o respiro, contexto, a
/// área de entrada com uma linha de texto e o rodapé.
const CHROME_ROWS: u16 = 6 + PANEL_GAP_ROWS + INPUT_FRAME_ROWS;
/// Linhas de texto da área de entrada com o rascunho vazio ou curto: um
/// pouco de altura para escrever. Numa janela baixa, uma só.
pub const REST_INPUT_ROWS: u16 = 3;
/// A menor janela em que a área de entrada tem a altura de repouso.
const ROOMY_HEIGHT: u16 = 20;

/// Quantas linhas de texto a área de entrada tem em repouso numa janela de
/// `height` linhas.
fn rest_rows(height: u16) -> u16 {
    if height >= ROOMY_HEIGHT {
        REST_INPUT_ROWS
    } else {
        1
    }
}

/// Máximo de linhas de texto da área de entrada.
pub const MAX_INPUT_ROWS: u16 = 8;
/// Largura da barra lateral (com a coluna divisória): um quarto da janela,
/// dentro destes limites.
const SIDEBAR_MIN: u16 = 20;
const SIDEBAR_MAX: u16 = 28;
/// Abaixo desta largura de janela a barra lateral é ocultada, para o
/// terminal não ficar estreito demais.
pub const SIDEBAR_MIN_WINDOW: u16 = 64;
/// Menor largura que uma barra lateral de largura escolhida pode ter.
pub const SIDEBAR_FLOOR: u16 = 12;

/// Como a barra lateral é pedida: se aparece e com que largura.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Side {
    pub enabled: bool,
    /// Largura escolhida nas configurações. `None`: automática.
    pub width: Option<u16>,
    /// À direita da janela, e não à esquerda.
    pub right: bool,
}

impl Side {
    /// A barra lateral como a aplicação a pede agora.
    pub fn of(app: &App) -> Self {
        Self {
            enabled: app.sidebar_enabled(),
            width: app.settings().sidebar_width(),
            right: app.settings().sidebar_right(),
        }
    }
}

impl From<bool> for Side {
    /// Com a largura automática.
    fn from(enabled: bool) -> Self {
        Self {
            enabled,
            width: None,
            right: false,
        }
    }
}

/// Largura ocupada pela barra lateral (com a divisória) em uma janela de
/// `cols` colunas; zero quando ela não é exibida. Uma largura escolhida
/// vale entre [`SIDEBAR_FLOOR`] e metade da janela: o terminal não some.
pub fn sidebar_width(cols: u16, side: impl Into<Side>) -> u16 {
    let side = side.into();
    if !side.enabled || cols < SIDEBAR_MIN_WINDOW {
        return 0;
    }
    match side.width {
        Some(width) => width.clamp(SIDEBAR_FLOOR, cols / 2),
        None => (cols / 4).clamp(SIDEBAR_MIN, SIDEBAR_MAX),
    }
}

/// A partir desta altura de janela as abas têm uma linha de respiro acima e
/// outra abaixo do nome; antes dela, o terminal não tem linhas para ceder.
const ROOMY_ROWS: u16 = 28;

/// Regiões da interface para um dado tamanho de janela.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Regions {
    pub header: Rect,
    /// Conteúdo da barra lateral; largura zero quando oculta.
    pub sidebar: Rect,
    /// Coluna que separa a barra lateral do restante.
    pub divider: Rect,
    /// A linha com os nomes das abas.
    pub tabs: Rect,
    /// Linhas de respiro acima e abaixo dela (0 em janelas baixas).
    pub tab_pad: u16,
    pub rule: Rect,
    /// Parte visível do terminal da aba ativa. Pode ter menos linhas que o
    /// PTY enquanto a área de entrada está expandida.
    pub panel: Rect,
    pub context: Rect,
    pub input: Rect,
    /// Só na tela inicial de um chat sem abas: o que fica logo abaixo da
    /// caixa do prompt (o agente que ele abre, as teclas).
    pub below: Rect,
    pub footer: Rect,
}

impl Regions {
    /// Calcula as regiões. `input_rows` é quantas linhas de texto o rascunho
    /// pede; o valor é limitado ao que a janela comporta. A região da área
    /// de entrada tem essas linhas mais as da borda.
    pub fn compute(area: Rect, sidebar: impl Into<Side>, input_rows: u16) -> Self {
        let body_y = area.y + 1;
        let body_height = area.height.saturating_sub(2);
        let sidebar = sidebar.into();
        let side = sidebar_width(area.width, sidebar);
        let width = area.width - side;
        // À direita, a divisória vem antes da barra; à esquerda, depois.
        let (x, bar_x, divider_x) = if sidebar.right {
            (area.x, area.x + width + side.min(1), area.x + width)
        } else {
            (area.x + side, area.x, area.x + side.saturating_sub(1))
        };

        // O painel é dimensionado para a área de entrada em repouso; o que
        // o rascunho pede a mais cresce por cima dele.
        let rest = rest_rows(area.height);
        let tab_pad = u16::from(area.height >= ROOMY_ROWS);
        let pad = 2 * tab_pad;
        let pty_rows = area.height.saturating_sub(CHROME_ROWS + pad + rest - 1);
        let input_rows = input_rows.clamp(rest, max_input_rows(pty_rows).max(rest));
        let panel_rows = pty_rows.saturating_sub(input_rows - rest);
        let row = |offset: u16, height: u16| Rect::new(x, body_y + offset, width, height);

        Self {
            header: Rect::new(area.x, area.y, area.width, 1),
            sidebar: Rect::new(bar_x, body_y, side.saturating_sub(1), body_height),
            divider: Rect::new(divider_x, body_y, side.min(1), body_height),
            tabs: row(tab_pad, 1),
            tab_pad,
            rule: row(1 + pad, 1),
            panel: row(2 + pad, panel_rows),
            context: row(2 + pad + panel_rows + PANEL_GAP_ROWS, 1),
            input: row(
                3 + pad + panel_rows + PANEL_GAP_ROWS,
                input_rows + INPUT_FRAME_ROWS,
            ),
            below: Rect::default(),
            footer: Rect::new(
                area.x,
                area.y + area.height.saturating_sub(1),
                area.width,
                1,
            ),
        }
    }

    /// As regiões da tela inicial de um chat sem abas: a caixa do prompt,
    /// com `box_cols` colunas, sai do pé e vai para o meio do painel, com a
    /// marca acima e o agente abaixo; a barra de contexto fica na última
    /// linha. Sem altura para tudo, a marca é a primeira a encolher.
    pub fn home(mut self, box_cols: u16, draft_rows: u16) -> Self {
        let top = self.panel.y;
        let end = self.input.y + self.input.height;
        // Aqui a caixa não tem a altura de repouso das conversas: uma linha,
        // que cresce com o que se escreve.
        let input_rows = (draft_rows.max(1) + INPUT_FRAME_ROWS).min(self.input.height);
        // O que sobra para a marca e para o que fica abaixo da caixa.
        let free = (end - top).saturating_sub(1 + input_rows);
        let agent = free.min(1);
        let logo = super::home::LOGO_ROWS.min(free - agent);
        let below = agent + (super::home::BELOW_ROWS - 1).min(free - agent - logo);
        let pad = (free - logo - below) / 2;
        let width = box_cols.min(self.panel.width);
        let x = self.panel.x + (self.panel.width - width) / 2;
        let input_y = top + pad + logo;
        self.context = Rect::new(self.panel.x, end - 1, self.panel.width, 1);
        self.panel = Rect::new(self.panel.x, top, self.panel.width, pad + logo);
        self.input = Rect::new(x, input_y, width, input_rows);
        self.below = Rect::new(x, input_y + input_rows, width, below);
        self
    }

    /// A janela comporta a interface?
    pub fn fits(area: Rect) -> bool {
        area.width >= MIN_WIDTH && area.height >= MIN_HEIGHT
    }
}

/// Quantas linhas a área de entrada pode ocupar sem esconder mais da metade
/// de um painel de `pty_rows` linhas.
fn max_input_rows(pty_rows: u16) -> u16 {
    (1 + pty_rows / 2).min(MAX_INPUT_ROWS)
}

/// Tamanho do terminal (PTY) para uma janela de `cols` × `rows`.
pub fn panel_size(cols: u16, rows: u16, sidebar: impl Into<Side>) -> TermSize {
    let regions = Regions::compute(Rect::new(0, 0, cols, rows), sidebar, 1);
    TermSize::new(regions.panel.width, regions.panel.height)
}

/// Retângulo de `width` × `height` centralizado em `area` (limitado a ela).
pub fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_tile_the_whole_window() {
        let r = Regions::compute(Rect::new(0, 0, 100, 30), true, 1);
        assert_eq!(r.header, Rect::new(0, 0, 100, 1));
        assert_eq!(r.sidebar, Rect::new(0, 1, 24, 28));
        assert_eq!(r.divider, Rect::new(24, 1, 1, 28));
        assert_eq!(r.tabs, Rect::new(25, 2, 75, 1));
        assert_eq!(r.tab_pad, 1);
        assert_eq!(r.rule, Rect::new(25, 4, 75, 1));
        assert_eq!(r.panel, Rect::new(25, 5, 75, 17));
        // Uma linha em branco separa o painel da barra de contexto.
        assert_eq!(r.context, Rect::new(25, 23, 75, 1));
        // A caixa de entrada: três linhas de texto entre as duas da borda.
        assert_eq!(r.input, Rect::new(25, 24, 75, 5));
        assert_eq!(r.footer, Rect::new(0, 29, 100, 1));
        assert_eq!(panel_size(100, 30, true), TermSize::new(75, 17));
        // Numa janela baixa, a caixa fica com uma linha de texto.
        let low = Regions::compute(Rect::new(0, 0, 100, 16), true, 1);
        assert_eq!(low.input.height, 1 + INPUT_FRAME_ROWS);
    }

    #[test]
    fn sidebar_width_follows_the_window() {
        assert_eq!(sidebar_width(200, true), 28);
        assert_eq!(sidebar_width(100, true), 25);
        assert_eq!(sidebar_width(80, true), 20);
        // Janela estreita ou barra desligada: o painel fica com tudo.
        assert_eq!(sidebar_width(63, true), 0);
        assert_eq!(sidebar_width(200, false), 0);

        let r = Regions::compute(Rect::new(0, 0, 60, 20), true, 1);
        assert_eq!(r.sidebar.width, 0);
        assert_eq!(r.divider.width, 0);
        assert_eq!(r.panel, Rect::new(0, 3, 60, 9));
        assert_eq!(panel_size(100, 30, false), TermSize::new(100, 17));
    }

    #[test]
    fn input_grows_over_the_panel_without_resizing_the_pty() {
        let window = Rect::new(0, 0, 100, 30);
        let base = Regions::compute(window, true, 1);
        let grown = Regions::compute(window, true, 6);
        assert_eq!(base.input.height, REST_INPUT_ROWS + INPUT_FRAME_ROWS);
        assert_eq!(grown.input.height, 6 + INPUT_FRAME_ROWS);
        assert_eq!(grown.panel.height, base.panel.height - 3);
        assert_eq!(grown.panel.y, base.panel.y, "o painel é cortado embaixo");
        assert_eq!(grown.context.y, base.context.y - 3);
        assert_eq!(grown.footer, base.footer);
        // O tamanho pedido aos programas não depende do rascunho.
        assert_eq!(panel_size(100, 30, true), TermSize::new(75, 17));

        // Há um teto, e o painel nunca perde mais da metade das linhas.
        assert_eq!(
            Regions::compute(window, true, 50).input.height,
            MAX_INPUT_ROWS + INPUT_FRAME_ROWS
        );
        let short = Regions::compute(Rect::new(0, 0, 100, 14), true, 50);
        assert_eq!(short.input.height, 3 + INPUT_FRAME_ROWS);
        assert_eq!(short.panel.height, 3);
        assert_eq!(
            Regions::compute(window, true, 0).input.height,
            REST_INPUT_ROWS + INPUT_FRAME_ROWS
        );
        // Todas as regiões cabem na janela, uma embaixo da outra.
        for rows in [1, 4, 50] {
            let r = Regions::compute(window, true, rows);
            assert_eq!(r.context.y, r.panel.y + r.panel.height + PANEL_GAP_ROWS);
            assert_eq!(r.input.y, r.context.y + 1);
            assert_eq!(r.input.y + r.input.height, r.footer.y);
        }
    }

    #[test]
    fn tiny_window_never_underflows() {
        let r = Regions::compute(Rect::new(0, 0, 10, 3), true, 1);
        assert_eq!(r.panel.height, 0);
        assert!(!Regions::fits(Rect::new(0, 0, 10, 3)));
        let r = Regions::compute(Rect::new(0, 0, 1, 1), true, 9);
        assert_eq!(r.panel.height, 0);
        // O motor nunca recebe um terminal menor que o mínimo suportado.
        assert_eq!(panel_size(1, 1, true), TermSize::new(2, 1));
    }

    #[test]
    fn centered_is_clamped() {
        let area = Rect::new(0, 0, 20, 10);
        assert_eq!(centered(area, 10, 4), Rect::new(5, 3, 10, 4));
        assert_eq!(centered(area, 50, 40), area);
    }

    #[test]
    fn a_chosen_sidebar_width_is_kept_within_what_leaves_room_for_the_terminal() {
        let side = |width: u16| Side {
            enabled: true,
            width: Some(width),
            right: false,
        };
        assert_eq!(sidebar_width(120, side(34)), 34);
        // Nem estreita a ponto de não mostrar nada, nem mais que metade.
        assert_eq!(sidebar_width(120, side(3)), SIDEBAR_FLOOR);
        assert_eq!(sidebar_width(120, side(200)), 60);
        assert_eq!(sidebar_width(80, side(60)), 40);
        // Em uma janela estreita, ou com a barra desligada, ela não aparece.
        assert_eq!(sidebar_width(SIDEBAR_MIN_WINDOW - 1, side(34)), 0);
        let hidden = Side {
            enabled: false,
            width: Some(34),
            right: false,
        };
        assert_eq!(sidebar_width(120, hidden), 0);
        // O painel fica com o resto da largura.
        assert_eq!(panel_size(120, 30, side(34)), TermSize::new(86, 17));
        assert_eq!(panel_size(120, 30, true), TermSize::new(92, 17));
        assert_eq!(
            Side::from(true),
            Side {
                enabled: true,
                width: None,
                right: false,
            }
        );
    }
}
