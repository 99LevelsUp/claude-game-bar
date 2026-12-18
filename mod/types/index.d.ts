// The state the game-bar mod keeps in `$.state`, so the status line redraws exactly
// when it changes. Each value names the load of the hooks module that wrote it: `$.state`
// outlives a reload, the bridge child does not, so a value from another load is never drawn.

/** The newest frame the bridge relayed, and the size it was drawn for. */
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

/** How long ago the bridge last said anything: `faint` after 5 s, `lost` after 30 s. */
export type GameBarLink = 'live' | 'faint' | 'lost'

/** Where the session's skin draws under the prompt: through this mod, or the statusLine command. */
export type GameBarPlacement = 'mod' | 'command'

/** What the status line shows besides the frame. */
export type GameBarView = {
  /** The load of the hooks module that stored it. */
  load: string
  link: GameBarLink
  /** One line drawn in place of the frame, or null. */
  notice: string | null
  /** Null until the bridge has reported the session's placements. */
  placement: GameBarPlacement | null
}

declare module 'claude-code' {
  interface PluginState {
    'game-bar': {
      frame: GameBarFrame | null
      view: GameBarView | null
    }
  }
}
