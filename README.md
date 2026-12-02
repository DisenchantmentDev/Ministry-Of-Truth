# Ministry of Truth

Ministry of Truth is a desktop notebook for tracking lore during Minecraft roleplay events, allowing staff members to keep notes on nations, players, and major events in one centralized project, designed with the complexities of these events in mind.

The app is written in Rust with [egui](https://github.com/emilk/egui) and [eframe](https://github.com/emilk/egui/tree/master/crates/eframe).

## What it is

Roleplay events produce a lot of connected information. This information, as we have found in Ish's state, can be a nightmare to track, and finding a clean solution that prevents information from being lost, but also standardizes the format, has been nearly impossible. Thus, Ministry of Truth was born. 

Ministry of Truth stores each piece of information as a page. Pages hold structured fields (ex. which nation a player belongs to or what day an event happened) as well as a Markdown formatted field for extra notes to be written by the staff member. All information in the structured fields are used to create a structured tree of information, and also are automatically populated into a timeline.

## Current features

### Projects

- A project is a folder. Creating a project writes a `project.json` file with the project name and an optional Day 1 date.
- Pages are plain Markdown files with a YAML header. Both notes and the folders that contain them have a markdown file associated with them. The app reads and writes these files directly, so a project can be copied, backed up, or put under version control.
- The project tree on the left shows folders and pages. Folders and pages can be created, renamed, and deleted.
- The root folder allows you to set which day is the current day, which changes how the timeline renders certain events

### Page types

| Type    | Structured fields                                                        |
|---------|--------------------------------------------------------------------------|
| Note    | Title and Markdown body only                                             |
| Nation  | Leaders, location, founded day, and relations to other nations           |
| Player  | Nation, Discord name, and death day                                      |
| Event   | Day, event type, location, nations, and participants                     |
| Conflict| Start day, end day, nation participants, player participants                    |
| Location|  N/A                   |

Relations between nations use one of four stances: Allied, Hostile, Neutral, or Vassal.

Event types are Assassination, War, Battle, Diplomacy, and Other.

Templates are available for blank notes, assassinations, wars, players, nations, conflicts, and locations. Plain events are created from a nation's Events tab.

A nation page has four tabs:

- **Notes** holds the Markdown body.
- **Events** lists every event that names the nation, and creates a new linked event.
- **Relations** edits the stance toward other nations.
- **Map** lists each map with the number of chunks the nation holds on it, and opens the map.

A nation also has a **Map color**. If none is set, the app picks a stable color from the page's id.

### Links

- In the markdown editor, use `[[Title]]` format to quickly link to another file in the project. A link resolves by page title or by file name.
- Clicking a resolved link opens the page. Unresolved links are marked "(missing)" in the preview, and a button creates a note with that title.
- Renaming a page updates the wiki links, leader lists, nation fields, and event fields that refer to the old title in other pages.

### Editing

- Each page can be viewed in four modes: Edit (source only), Preview (rendered Markdown), Split (source and preview side by side), and Live (styled source editing).
- Pages can open in floating windows that can be moved and resized. This lets two pages stay visible at once.
- Save with `Ctrl+S` or from the File menu. Switching pages and closing a project also save the open page.

### Timeline

- The timeline is drawn as a vertical axis. It shows events, nation foundings, conflict starts and ends, and recorded player deaths. Each entry is a labeled card you can click to open its page.
- Entries are grouped under a heading for each day. If a Day 1 date is set, each day shows its calendar date. Stretches of days with nothing in them collapse into an "N days later" break.
- Every day field (event day, founded day, death day, conflict start and end) can also have a time. Time is measured from the start of the day's session: 0:00 is the start, 1:00 is an hour in. Tick **at** next to the day to set it.
- Within a day, entries are sorted by time. Entries with no time come first.
- A conflict is drawn as a colored bar beside the axis, running from its start to its end. Overlapping conflicts get separate columns. A conflict with no end day fades out at the bottom to show it is ongoing. Hover a bar for its range and click it to open the page.
- Events without a day appear at the end under "Undated".
- Days start at 1. Any day of 0 or less, such as a nation founded before the event, goes into one "Pre event" block at the top. Only whether the day is 0 or less matters, not the number, so entries in that block are sorted by time of day only.

### Maps and borders

- A map is an image of the game world, such as a PNG exported from Xaero's World Map. Choose **Import** under Maps in the project tree, pick the image, and set where it sits in the world.
- Xaero's images carry no coordinates, so each map has a calibration: pixels per block and the block position of the top-left corner. The Calibration panel can compute these from one or two reference pixels whose block coordinates you know.
- Territory is drawn per chunk (16 by 16 blocks). Select a nation in the legend, then paint chunks with the Brush, Rectangle, or Fill tool. The Eraser clears chunks, and Pick selects the nation under the cursor. Each chunk has at most one owner.
- Claimed chunks show as a tinted shape in the nation's color with an outline. The legend shows each nation's chunk count and area.
- Pan by dragging with the middle or right mouse button (or hold Space), and zoom with the scroll wheel. Undo and redo with `Ctrl+Z` and `Ctrl+Shift+Z`. Tool keys are B, R, F, E, and I.
- Maps save with `Ctrl+S`, when you switch views, and when you close the project.
- Each map is a folder under `maps/` with `map.json` (calibration), the image, and `claims.json` (chunks per nation, stored as runs). Claims refer to nation pages by id, so renaming a nation keeps its territory.
- Importing Xaero's world map folder (the `.xwmc` region files) is not supported yet. Export an image from Xaero's World Map instead.

## Planned features

These features are not yet implemented.

### Map extras

- **Importing Xaero's world map folder** directly, without exporting an image first.
- **Events and locations on the map**, placed at block coordinates.
- **Border history** that changes with the timeline, so territory can be shown on a given day.

### Ticket import and tracking

- **Ticket import** would bring in JSON exports of tickets from Eivlys, State's in-house ticket bot, for built-in tracking and logging of tickets. 
- Users will be able to categorize these tickets, filter them, and link them to other notes easily by mentioning players involved, quickly creating event notes, and logging the entire ticket conversation locally for quick reference. 
- If a ticket is unresolved and still open in discord, the ticket will instead take the form of a quick link to the discord channel, allowing the same categorization and planning, but bringing the user to Discord instead of having the ticket locally.
- Just imagine the Ticket spreadsheet that we had in 2.7, except built in.

### Live collaborative editing

- Be able to share projects with other staff members without manually sharing zip files
- More or less putting each MoT project onto the cloud.
- Not entirely sure how this looks yet, but it's a goal to have this

## Project layout

A new project has this structure:

```text
my-project/
├── project.json
├── index.md
├── nations/
│   └── index.md
├── players/
│   └── index.md
└── events/
    └── index.md
```

Nation, player, and event pages are filed in `nations/`, `players/`, and `events/`. Notes are filed in the folder selected in the tree.

## Building and running

Requirements:

- Rust 1.92 or newer.
- On Debian or Ubuntu, the packages needed by eframe:

  ```sh
  sudo apt-get install libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libssl-dev
  ```

Run the desktop app:

```sh
cargo run --release
```

Run the tests:

```sh
cargo test
```

### Web build

MoT is not built with the web build in mind,The web build uses [Trunk](https://trunkrs.dev/) and the `wasm32-unknown-unknown` target.

1. Install the target with `rustup target add wasm32-unknown-unknown`.
2. Install Trunk with `cargo install --locked trunk`.
3. Run `trunk serve` and open `http://127.0.0.1:8080`.

Run `trunk build --release` to produce a static site in `dist`.
