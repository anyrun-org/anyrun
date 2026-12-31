# niri-workspace

Manage workspaces in Niri.

## Usage

Search for a workspace to focus (or manage).  Can also create new workspaces.

By default, selecting a workspace will focus it.  The `SelectAlt` key binding action will instead present a menu of actions to perform on the selected workspace.

## Configuration

```ron
// <Anyrun config dir>/niri-workspace.ron
Config(
  // How many matching workspaces to display:
  max_entries: 2,

  // The icon to use for workspaces:
  icon: "network-workgroup",

  // Focus destination workspace when moving windows:
  follow_window: true,
  
  // The title of the item for creating a new workspace:
  create_title: "Create new Niri workspace",
)
```
