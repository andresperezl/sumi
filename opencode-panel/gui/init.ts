import plugin from "@opencode/plugin"
import ui from "@opencode/ui"
import { createModel, type Model, type Moment, type Session } from "./model"
import { createPictures } from "./pictures"

const INSTALL = "curl -fsSL https://raw.githubusercontent.com/andresperezl/sumi/main/install.sh | sh"
const THUMB = 52

export default plugin.defineWindow((ctx) => {
  const Server = ctx.GetService("Server")
  const Images = ctx.GetService("Images")
  const Layout = ctx.GetService("Layout")
  const Menu = ctx.GetService("Menu")
  const I18n = ctx.GetService("I18n")
  const Store = ctx.GetService("Store")
  // Saved with the app: whether to list every sumi session on the machine, or only this conversation's.
  const showAll = Store.Value("show-all", false)
  const scope = { all: () => showAll.Get() === true }
  const changed = ctx.CreateSignal()
  const notify = () => changed.Fire()

  // A picture found gone means the strip is out of date too.
  const picture = createPictures(Server, Images, notify, () => {
    for (const item of views.values()) item.model.reload()
  })

  // Mid greys behind transparent pictures, so that both black and white ink show on either theme.
  const SIDE = 512
  const squares = new Uint8Array(SIDE * SIDE * 4)
  for (let at = 0; at < squares.length; at += 4) {
    const shade = ((((at / 4) % SIDE) >> 3) + (Math.floor(at / 4 / SIDE) >> 3)) % 2 ? 0x9c : 0xb0
    squares.set([shade, shade, shade, 255], at)
  }
  const checker = Images.FromRgba(squares, SIDE, SIDE)

  // The checkerboard is pinned under the picture, which gives the pair its size.
  const onPaper = (w: number, h: number, image: number, props: any) =>
    ui.box({ w, h }, [
      ...(checker === null ? [] : [ui.image({ image: checker, pin: { left: 0, top: 0 }, w, h, fit: "cover", radius: props.radius })]),
      ui.image({ image, pin: { left: 0, top: 0 }, w, h, fit: "contain", ...props }),
    ])

  const views = new Map<string, { model: Model; seen: number; stale: boolean }>()

  function view(viewer: string, directory: string) {
    let found = views.get(viewer)
    if (!found) {
      found = { model: createModel(Server, notify, directory, viewer, scope), seen: Date.now(), stale: true }
      views.set(viewer, found)
    }
    found.seen = Date.now()
    if (found.stale) {
      found.stale = false
      found.model.refresh()
    }
    return found.model
  }

  // Panels on screen follow along; the others catch up when they are next drawn.
  function update() {
    for (const item of views.values()) {
      if (Date.now() - item.seen < 90_000) item.model.refresh()
      else item.stale = true
    }
  }
  showAll.Changed.Connect(() => {
    for (const item of views.values()) item.model.rescope()
  })
  Server.OnEvent("rpc.sumi.").Connect(update)
  Server.Connected.Connect((up: boolean) => up && update())

  // Keeps "2 min ago" honest.
  function tick() {
    notify()
    task.delay(30, tick)
  }
  task.delay(30, tick)

  function ago(atMs: number) {
    const seconds = Math.max(0, Math.round((Date.now() - atMs) / 1000))
    if (seconds < 45) return "just now"
    if (seconds < 3600) return I18n.RelativeTime(-Math.max(1, Math.round(seconds / 60)), "minute")
    if (seconds < 86_400) return I18n.RelativeTime(-Math.round(seconds / 3600), "hour")
    return I18n.RelativeTime(-Math.round(seconds / 86_400), "day")
  }

  const thumbKey = (moment: Moment) => `sumi-moment-${moment.seq}`

  const label = (session: Session) => session.name ?? session.session
  const idle: Record<string, string> = {
    parked: "Parked while idle",
    closed: "Closed",
    died: "Stopped unexpectedly",
    unsupported: "Started by an older sumi; restart it to watch",
  }

  function message(title: string, body: string, extra?: any) {
    return ui.col({ w: "full", grow: 1, center: true, gap: 8, pad: 24 }, [
      ui.icon("photo", { size: 24, color: "text-weaker" }),
      ui.text(title, { weight: "medium", textAlign: "center" }),
      ui.text(body, { color: "text-weak", size: 12, textAlign: "center", maxW: 320 }),
      ...(extra ? [extra] : []),
    ])
  }

  function waiting(text: string) {
    return ui.col({ w: "full", grow: 1, center: true, gap: 8 }, [ui.loader({}), ui.text(text, { color: "text-weak", size: 12 })])
  }

  /** This conversation has no session to show: say so, and where the others are. */
  function conversationEmpty(model: Model) {
    if (model.checking() > 0) return waiting("Looking for this conversation's sessions")
    const older = model.unwatchable()
    return message(
      "No sumi session in this conversation yet",
      `The picture appears here when sumi draws for it. Turn on "All sessions" to see every session on this machine.${older ? " Sessions started by an older sumi can't be watched." : ""}`,
      ui.button({ text: "Show all sessions", size: "small", variant: "neutral", onPress: () => showAll.Set(true) }),
    )
  }

  /** What to say when there is nothing to show. */
  function empty(model: Model) {
    const status = model.status()
    switch (status.kind) {
      case "connecting":
      case "starting":
        return waiting("Looking for sumi")
      case "unavailable":
        return message("Not available here", "The sumi plugin isn't running on the server this conversation uses.")
      case "offline":
        return message("Can't reach the server", "The panel catches up when the connection returns.")
      case "missing":
        return message(
          "sumi isn't installed",
          "Install sumi 0.2.0 or newer where OpenCode runs. This panel notices on its own.",
          ui.text(INSTALL, { mono: true, size: 11, selectable: true, color: "text-weak", textAlign: "center", maxW: 320 }),
        )
      case "old":
        return message(
          "This sumi can't be watched yet",
          `Version ${status.version} is installed, and watching needs 0.2.0 or newer. Update it and this panel notices on its own.`,
        )
      case "newer":
        return message("sumi is newer than this plugin", "Update the sumi plugin to keep watching.")
      case "failed":
        return message("Can't watch sumi right now", `${(status.message ?? "").slice(0, 200)}\nTrying again shortly.`)
      default:
        if (!model.all()) return conversationEmpty(model)
        if (model.sessions().some((item) => item.state === "unsupported"))
          return message(
            "An older sumi is still running",
            "Its sessions can't be watched. Close them, turn sumi off and on in /mcp, then draw again.",
          )
        return message("Nothing drawn yet", "When sumi draws, the picture appears here and keeps up on its own.")
    }
  }

  async function pickSession(model: Model) {
    const all = [...model.sessions()].filter((item) => item.seq > 0).sort((a, b) => b.atMs - a.atMs)
    const shown = model.current()?.session
    const entry = (item: Session) => ({
      id: item.session,
      title: label(item),
      detail: [item.name ? item.session : null, item.state === "running" ? ago(item.atMs) : item.state].filter(Boolean).join(" · "),
      checked: item.session === shown,
    })
    const mine = all.filter((item) => item.mine !== null)
    const others = all.filter((item) => item.mine === null)
    const items: any[] = []
    if (mine.length) items.push({ kind: "group", title: "This conversation" }, ...mine.map(entry))
    if (others.length) items.push({ kind: "group", title: mine.length ? "Others" : "Sessions" }, ...others.map(entry))
    items.push({ kind: "separator" }, { id: "@follow", title: "Follow this conversation", checked: model.chosen() === null })
    const picked = await Menu.OpenAsync({ anchorKey: "sumi-session", items, label: "sumi sessions" })
    if (picked) model.choose(picked === "@follow" ? null : picked)
  }

  // Pictures trail the changes they show, by seconds or much longer on large documents.
  function watching(session: Session) {
    const behind = (session.picture ?? 0) < session.seq
    return ui.row({ gap: 6, align: "center", help: "Each picture arrives some time after sumi pauses" }, [
      ui.box({ w: 6, h: 6, radius: 3, fill: behind ? "status-warning" : "status-success" }),
      ui.text(behind ? "Picture pending" : "Watching", { size: 12, color: "text-weak" }),
    ])
  }

  function scopeToggle(model: Model) {
    return ui.row(
      { key: "scope", gap: 6, align: "center", help: "Show every sumi session on this machine, not only this conversation's" },
      [
        ui.text("All sessions", { size: 12, color: "text-weak" }),
        ui.switch({ key: "all-sessions", label: "Show all sumi sessions", checked: model.all(), onChange: (event: any) => showAll.Set(event.checked) }),
      ],
    )
  }

  function header(model: Model, session: Session) {
    const story = model.story()
    const following = model.following()
    const newer = !following && story ? story.moments.length - 1 - model.index() : 0
    const right = !following
      ? ui.button({ text: newer > 0 ? `Latest · ${newer} newer` : "Latest", size: "small", variant: "neutral", onPress: () => model.latest() })
      : session.state === "running"
        ? watching(session)
        : null
    return ui.row({ key: "header", w: "full", gap: 8, align: "center", h: 26 }, [
      ui.row(
        {
          key: "sumi-session",
          role: "button",
          label: "Choose a sumi session",
          focusable: true,
          menuTrigger: true,
          onPress: () => pickSession(model),
          hover: "surface-hover",
          radius: 6,
          px: 6,
          py: 3,
          ml: -6,
          gap: 4,
          align: "center",
          shrink: true,
        },
        [ui.text(label(session), { weight: "medium", truncate: true, shrink: true }), ui.icon("chevron-down", { size: 14, color: "text-weak" })],
      ),
      ui.spacer({}),
      scopeToggle(model),
      ...(right ? [right] : []),
    ])
  }

  function note(model: Model, session: Session, moment: Moment | undefined) {
    if (moment?.dropped) return "Later undone: not part of the current document"
    if (session.full) return "Eight others are watching, so this checks every few seconds"
    if (!model.following()) return ""
    const pending = model.story()?.pending ?? 0
    if (moment && pending)
      return session.state === "running"
        ? "Changed since this picture; the next one comes after sumi pauses"
        : `The last ${pending === 1 ? "change has" : `${pending} changes have`} no picture`
    return idle[session.state] ?? ""
  }

  function thumb(image: number, moment: Moment) {
    const scale = Math.min((THUMB - 4) / moment.width, 38 / moment.height)
    const w = Math.max(1, Math.round(moment.width * scale))
    const h = Math.max(1, Math.round(moment.height * scale))
    return onPaper(w, h, image, { radius: 2, opacity: moment.dropped ? 0.4 : 1 })
  }

  function strip(model: Model, directory: string, session: Session, width: number) {
    const story = model.story()!
    const at = model.index()
    const count = story.moments.length
    const room = Math.max(1, Math.floor((width - 24 - 2 * 28 - 8) / (THUMB + 4)))
    const start = model.following() ? Math.max(0, count - room) : Math.max(0, Math.min(at - Math.floor(room / 2), count - room))
    const thumbs = story.moments.slice(start, start + room).map((moment, offset) => {
      const index = start + offset
      const held = picture(directory, session.session, session.epoch, moment, 128)
      const earlier = story.moments[index - 1]
      return ui.row({ key: `moment-${moment.seq}`, gap: 4, align: "center" }, [
        // A rule between one document and the next.
        ...(offset && earlier && earlier.doc !== moment.doc ? [ui.box({ w: 1, h: 28, fill: "border-base" })] : []),
        ui.box(
          {
            key: thumbKey(moment),
            w: THUMB,
            h: 42,
            radius: 6,
            clip: 6,
            center: true,
            fill: "surface-1",
            border: index === at ? "accent" : "border-weak",
            borderWidth: index === at ? 2 : 1,
            focusable: true,
            role: "button",
            label: `${moment.title}, ${ago(moment.atMs)}`,
            help: `${moment.title} · ${ago(moment.atMs)}`,
            helpSide: "top",
            onPress: () => model.show(index),
          },
          held.problem
            ? [ui.icon("photo", { size: 14, color: "text-weaker" })]
            : held.image !== undefined
              ? [thumb(held.image, moment)]
              : [],
        ),
      ])
    })
    const step = (by: number) => {
      if (at + by < 0) return model.older()
      model.show(at + by)
    }
    return ui.row({ key: "strip", w: "full", gap: 4, align: "center", justify: "center" }, [
      ui.iconButton({ key: "earlier", icon: "chevron-left", size: "small", label: "Earlier", disabled: at <= 0 && !story.more, onPress: () => step(-1) }),
      ...thumbs,
      ui.iconButton({ key: "later", icon: "chevron-right", size: "small", label: "Later", disabled: at >= count - 1, onPress: () => step(1) }),
    ])
  }

  const problems: Record<string, [string, string]> = {
    missing: ["This picture is gone", "sumi removes older pictures to save space. Pick another one below."],
    large: ["This picture is too large to show", "Pick another one below, or open the session's history with sumi."],
    broken: ["This picture can't be opened", "Its file may be damaged. Pick another one below, or try again."],
    unreachable: ["Couldn't fetch this picture", "The OpenCode server didn't answer. Try again in a moment."],
  }

  function stage(directory: string, session: Session, moment: Moment, width: number, height: number) {
    const held = picture(directory, session.session, session.epoch, moment)
    const content = (child: any) => ui.col({ key: "stage", w: "full", grow: 1, center: true }, [child])
    if (held.problem) {
      const [title, body] = problems[held.problem]!
      const again = ui.button({ text: "Try again", size: "small", variant: "neutral", onPress: () => picture.retry(held) })
      return content(message(title, body, again))
    }
    const loaded = held.image !== undefined && Images.State(held.image).status === "loaded"
    // Small canvases grow a little, never into a blur.
    const scale = Math.min(width / moment.width, height / moment.height, 2)
    const w = Math.max(1, Math.floor(moment.width * scale))
    const h = Math.max(1, Math.floor(moment.height * scale))
    return content(
      loaded
        ? onPaper(w, h, held.image!, { radius: 4, preview: true, label: `${label(session)}, ${moment.title}` })
        : ui.col({ w, h, radius: 4, fill: "surface-1", center: true }, [ui.loader({})]),
    )
  }

  function body(model: Model, directory: string, width: number, height: number) {
    const session = model.current()
    if (!session)
      return model.status().kind === "ready"
        ? [ui.row({ key: "header", w: "full", h: 26, align: "center" }, [ui.spacer({}), scopeToggle(model)]), empty(model)]
        : [empty(model)]
    const story = model.story()
    const moment = story?.moments[model.index()]
    const provenance = session.mine === null ? "not from this conversation" : null
    const caption = moment ? [moment.title, ago(moment.atMs), provenance].filter(Boolean).join(" · ") : (provenance ?? "")
    const status = model.status()
    const rows = [
      header(model, session),
      ui.text(caption, { key: "caption", size: 12, color: "text-weak", truncate: true }),
    ]
    const hint = status.kind === "ready" ? note(model, session, moment) : "Not watching sumi at the moment"
    if (hint) rows.push(ui.text(hint, { key: "hint", size: 12, color: "text-weaker" }))
    const strips = story && story.moments.length > 1
    if (moment) rows.push(stage(directory, session, moment, width - 24, Math.max(80, height - 24 - (hint ? 98 : 74) - (strips ? 52 : 0))))
    else if (!story) rows.push(waiting("Reading the history"))
    else if (session.state === "running") rows.push(waiting("Waiting for the first picture"))
    else rows.push(message("No pictures of this design", "sumi only draws one while somebody is watching."))
    if (strips) rows.push(strip(model, directory, session, width))
    return rows
  }

  ctx.AddCommand({
    id: "open",
    title: "sumi: Watch pictures",
    slash: { name: "sumi" },
    bind: "mod+shift+u",
    run: () => Layout.TogglePanel("pictures"),
  })

  ctx.AddPanel({
    id: "pictures",
    title: "sumi",
    description: "Watch sumi draw",
    icon: "photo",
    render: (renderView, props) => {
      const model = view(props.sessionId, props.directory)
      const session = model.current()
      const story = model.story()
      const shown = story?.moments[model.index()]
      // Images report their own progress, which the memo has to see.
      const loading =
        session && shown ? (picture(props.directory, session.session, session.epoch, shown).image ?? "") : ""
      const progress = typeof loading === "number" ? Images.State(loading).status : ""
      const onKey = (event: any) => {
        const at = model.index()
        if (event.keyName === "ArrowLeft") at > 0 ? model.show(at - 1) : model.older()
        else if (event.keyName === "ArrowRight") model.show(at + 1)
        else if (event.keyName === "End") model.latest()
        else if (event.keyName === "Home") model.show(0)
        // Otherwise the focus ring lands on whatever takes the old control's place.
        const selected = model.story()?.moments[model.index()]
        if (selected) task.defer(() => Layout.Focus(thumbKey(selected)))
      }
      return renderView.Memo(
        `sumi-${props.sessionId}`,
        `${changed.Version()}:${showAll.Version()}:${props.width}:${props.height}:${progress}`,
        () =>
          ui.frame(
            {
              w: "full",
              h: "full",
              direction: "col",
              pad: 12,
              gap: 6,
              focusable: true,
              keys: ["ArrowLeft", "ArrowRight", "Home", "End"],
              onKey,
            },
            body(model, props.directory, props.width, props.height),
          ),
      )
    },
  })
})
