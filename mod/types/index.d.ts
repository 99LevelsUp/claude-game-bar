// The state the game-bar mod keeps in `$.state`, so the status line redraws exactly
// when it changes. Each value names the load of the hooks module that wrote it: `$.state`
// outlives a reload, the bar's child does not, so a value from another load is never drawn.

/** The newest frame the child sent, and the size it was drawn for. */
export type GameBarFrame = {
  /** The load of the hooks module that stored it. */
  load: string
  /** Counts the frames of that load. */
  seq: number
  /** The frame's lines, SGR and OSC 8 escapes included, without a final line break. */
  text: string
  /** The columns the frame was drawn for. */
  columns: number
  /** The rows the frame takes. */
  rows: number
}

/** How long ago the child last said anything: `faint` after 5 s, `lost` after 30 s. */
export type GameBarLink = 'live' | 'faint' | 'lost'

/** What the status line shows besides the frame. */
export type GameBarView = {
  /** The load of the hooks module that stored it. */
  load: string
  link: GameBarLink
  /** One line drawn in place of the frame, or null. */
  notice: string | null
}

/** Some cells that look the same: their text, its colour and the one behind it, null for the host's own. */
export type GameBarRun = [text: string, color: string | null, background: string | null]

/** One line of the settings window: a switch, one of several to choose from, a field to write into, or neither. */
export type GameBarRow = {
  name: string
  sample: string
  /** Whether the switch is on; only a switch has it. */
  isOn?: boolean
  /** Whether it is the one that is chosen; only a line that is one of several to choose from has it. */
  isChosen?: boolean
  /** What the field holds; only a field has it. */
  value?: string
  /** What to ask the bar to change it, as after `/game-bar`; what a field holds goes after it. */
  command: string
  /** What else can be done with it. */
  actions?: { label: string; command: string }[]
  /** How it looks: lines of runs. */
  preview?: GameBarRun[][]
}

/** What the settings window shows, as the bar said it last. */
export type GameBarWindow = {
  /** The name of the tab that is shown. */
  tab: string
  tabs: { name: string; title: string; command: string }[]
  notes: string[]
  rows: GameBarRow[]
}

declare module 'claude-code' {
  interface PluginState {
    'game-bar': {
      frame: GameBarFrame | null
      view: GameBarView | null
      window: { load: string; window: GameBarWindow } | null
    }
  }
}
