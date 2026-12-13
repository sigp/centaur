rex.action{
  name = "centaur_connect_hand",
  title = "Connect to Centaur Hand",
  category = "Centaur",
  keywords = "workflow terminal shell agent",
  run = function(ctx)
    local result, err = rex.session.new_window{
      session_id = ctx.session_id,
      window_label = "Centaur Hands",
      focus = true,
      layout = { block = {
        flavor = "com.superlogical.terminal.shell",
        label = "Centaur",
        options = { command = {os.getenv("HOME") .. "/.local/bin/centaur", "hands", "--tui"} },
      } },
    }
    if not result then error(tostring(err), 0) end
    return result
  end,
}
