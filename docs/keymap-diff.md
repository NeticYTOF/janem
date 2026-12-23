# Concord's actions against janem's keys

Made from `src/tui/keybindings/actions.rs` in the reference (v2.8.0, 79cc3c4) and
`crates/janem-tui/src/keymap.rs` in janem. Concord names an action for every area of its
screen; janem keeps one flat table. The tables say, for each of Concord's action names,
whether janem does that thing and how. `gap` means janem has nothing for it.

Checked name by name at 87ab48d: eleven of the gaps this file listed are now behaviour with
a key, a dispatch arm and a test, and they carry the key in the tables below.

### DefaultKeymapChord

| Concord action | how janem does it |
| --- | --- |
| Leader | a helper enum, not an action |
| Char | a helper enum, not an action |
| Ctrl | a helper enum, not an action |
| Key | a helper enum, not an action |
| ModifiedKey | a helper enum, not an action |

### PopupKeymapScope

| Concord action | how janem does it |
| --- | --- |
| Selectable | a helper enum, not an action |
| Scrollable | a helper enum, not an action |
| FilterableScrollable | a helper enum, not an action |
| Confirmation | a helper enum, not an action |

### SelectionAction

| Concord action | how janem does it |
| --- | --- |
| Next | down |
| Previous | up |

### SelectionKeySet

| Concord action | how janem does it |
| --- | --- |
| TextSafe | a helper enum, not an action |
| Navigation | a helper enum, not an action |

### ScrollAction

| Concord action | how janem does it |
| --- | --- |
| Down | a helper enum, not an action |
| Up | a helper enum, not an action |

### DashboardAction

| Concord action | how janem does it |
| --- | --- |
| Select | down / up |
| MessageShortcut | message |
| Back | dismiss |
| Quit | quit |
| StartComposer | compose |
| FocusPane | pane |
| CycleFocusForward | pane_next |
| CycleFocusBackward | pane_prev |
| OpenFocusedPaneFilter | gap |
| ResizePaneLeft | pane_wider / pane_narrower |
| ResizePaneRight | pane_wider / pane_narrower |
| HalfPageDown | **half_page_down**, on PageDown |
| HalfPageUp | **half_page_up**, on PageUp |
| JumpTop | gap |
| JumpBottom | newest |
| ScrollViewportDown | gap |
| ScrollViewportUp | gap |
| ScrollHorizontalLeft | gap |
| ScrollHorizontalRight | gap |
| ActivateFocused | open_selected |

### ProfilePopupTabAction

| Concord action | how janem does it |
| --- | --- |
| Global | the profile tab |
| Guild | the profile tab |

### ChannelSwitcherAction

| Concord action | how janem does it |
| --- | --- |
| Select | down / up |
| Close | dismiss |
| ActivateSelected | open_selected |
| MoveQueryCursorLeft | inside the input |
| MoveQueryCursorRight | inside the input |
| DeleteQueryChar | inside the input |
| InsertQueryChar | inside the input |

### NotificationInboxAction

| Concord action | how janem does it |
| --- | --- |
| Select | down / up |
| SwitchTab | pane_next |
| ActivateSelected | open_selected |
| MarkSelectedRead | acknowledge |
| MarkAllRead | acknowledge |

### NotificationInboxActionKind

| Concord action | how janem does it |
| --- | --- |
| MarkRead | acknowledge |
| MarkAllRead | acknowledge |

### SearchPopupAction

| Concord action | how janem does it |
| --- | --- |
| Select | down / up |
| Page | gap |
| Close | dismiss |
| ActivateSelected | open_selected |
| NextField | inside the input |
| PreviousField | inside the input |
| MoveCursorLeft | inside the input |
| MoveCursorRight | inside the input |
| DeleteChar | inside the input |
| InsertChar | inside the input |

### PopupListAction

| Concord action | how janem does it |
| --- | --- |
| Select | down / up |
| ActivateSelected | open_selected |
| ActivateShortcut | gap |

### AttachmentViewerAction

| Concord action | how janem does it |
| --- | --- |
| Previous | up |
| Next | down |
| OpenSelected | open_selected |
| CopyUrl | **viewer_copy_url**, on y |
| PlaySelected | **viewer_play**, on p / enter |
| DownloadSelected | **viewer_save**, on s |
| ToggleZoom | **zoom_toggle**, on z |
| ZoomIn | **zoom_in**, on + / = |
| ZoomOut | **zoom_out**, on - |

### ProfilePopupAction

| Concord action | how janem does it |
| --- | --- |
| Close | dismiss |
| Scroll | gap |
| NextField | inside the input |
| PreviousField | inside the input |
| SwitchTab | pane_next |
| StartOrCommitEdit | gap |
| PasteClipboard | **paste_clipboard**, on ctrl+v |
| Save | gap |
| SignOut | settings |
| EditText | gap |
| InsertChar | inside the input |

### PaneFilterAction

| Concord action | how janem does it |
| --- | --- |
| Select | down / up |
| Close | dismiss |
| Confirm | inside the input |
| DeleteChar | inside the input |
| MoveCursorLeft | inside the input |
| MoveCursorRight | inside the input |
| MoveCursorHome | inside the input |
| MoveCursorEnd | inside the input |
| Ignore | inside the input |
| InsertChar | inside the input |

### EmojiReactionPickerAction

| Concord action | how janem does it |
| --- | --- |
| Select | down / up |
| StartFilter | gap |
| CommitFilter | gap |
| DeleteFilterChar | inside the input |
| InsertFilterChar | inside the input |
| ActivateSelected | open_selected |
| ActivateShortcut | gap |
| TogglePinned | **pin_emoji**, on ctrl+f |

### PollVotePickerAction

| Concord action | how janem does it |
| --- | --- |
| Select | down / up |
| ToggleSelected | gap |
| Submit | send |
| ToggleShortcut | gap |

### ReactionUsersPopupAction

| Concord action | how janem does it |
| --- | --- |
| Back | dismiss |
| Activate | gap |
| Navigate | gap |

### OptionsCategoryShortcut

| Concord action | how janem does it |
| --- | --- |
| Display | a helper enum, not an action |
| Composer | a helper enum, not an action |
| Notifications | a helper enum, not an action |
| Voice | a helper enum, not an action |

### OptionsPopupAction

| Concord action | how janem does it |
| --- | --- |
| Close | dismiss |
| OpenCategory | settings |
| Select | down / up |
| ToggleSelected | gap |
| AdjustSelected | gap |

### VoiceParticipantAudioPopupAction

| Concord action | how janem does it |
| --- | --- |
| Select | down / up |
| AdjustVolume | gap |
| ToggleMuted | voice_mute |

### ComposerAction

| Concord action | how janem does it |
| --- | --- |
| OpenGifPicker | gifs |
| OpenInEditor | **open_in_editor**, on ctrl+e |
| OpenFilePicker | attach |
| PasteClipboard | **paste_clipboard**, on ctrl+v |
| InsertNewline | newline |
| Submit | send |
| Close | dismiss |
| ClearInput | gap |
| RemoveLastAttachment | gap |
| Translate | gap |
| EditText | gap |
| ToggleReplyPing | gap |
| InsertChar | inside the input |
| Ignore | inside the input |

### ComposerCompletionAction

| Concord action | how janem does it |
| --- | --- |
| Select | down / up |
| Confirm | inside the input |
| Cancel | dismiss |
| ToggleEmojiPin | gap |
| FallThrough | inside the input |

### LoginGlobalAction

| Concord action | how janem does it |
| --- | --- |
| Cancel | dismiss |

### LoginModeSelectAction

| Concord action | how janem does it |
| --- | --- |
| StartToken | the login screen |
| StartPassword | the login screen |
| StartQr | the login screen |
| Cancel | dismiss |

### LoginTextInputAction

| Concord action | how janem does it |
| --- | --- |
| Submit | send |
| Back | dismiss |
| DeletePreviousChar | inside the input |
| InsertChar | inside the input |
| Ignore | inside the input |

### LoginPasswordInputAction

| Concord action | how janem does it |
| --- | --- |
| Submit | send |
| SwitchField | the login screen |
| Back | dismiss |
| DeletePreviousChar | inside the input |
| InsertChar | inside the input |
| Ignore | inside the input |

### LoginMfaSelectAction

| Concord action | how janem does it |
| --- | --- |
| Choose | the login screen |
| Back | dismiss |
| Ignore | inside the input |

### LoginBusyAction

| Concord action | how janem does it |
| --- | --- |
| Cancel | dismiss |
| Ignore | inside the input |

## Counts

- Concord action names: 161
- janem bindings: 61
- closed since the first pass at this: 11
- still gaps: 28

## Still a gap, by area

- DashboardAction::OpenFocusedPaneFilter
- DashboardAction::JumpTop
- DashboardAction::ScrollViewportDown
- DashboardAction::ScrollViewportUp
- DashboardAction::ScrollHorizontalLeft
- DashboardAction::ScrollHorizontalRight
- SearchPopupAction::Page
- PopupListAction::ActivateShortcut
- ProfilePopupAction::Scroll
- ProfilePopupAction::StartOrCommitEdit
- ProfilePopupAction::Save
- ProfilePopupAction::EditText
- EmojiReactionPickerAction::StartFilter
- EmojiReactionPickerAction::CommitFilter
- EmojiReactionPickerAction::ActivateShortcut
- PollVotePickerAction::ToggleSelected
- PollVotePickerAction::ToggleShortcut
- ReactionUsersPopupAction::Activate
- ReactionUsersPopupAction::Navigate
- OptionsPopupAction::ToggleSelected
- OptionsPopupAction::AdjustSelected
- VoiceParticipantAudioPopupAction::AdjustVolume
- ComposerAction::ClearInput
- ComposerAction::RemoveLastAttachment
- ComposerAction::Translate
- ComposerAction::EditText
- ComposerAction::ToggleReplyPing
- ComposerCompletionAction::ToggleEmojiPin

## janem's own choices, not Concord's

Concord leaves some of these unbound or binds them somewhere this file could not find, so
these are janem's own and are recorded as such rather than as parity:

| action | key | why |
| --- | --- | --- |
| ComposerAction::ClearInput | ctrl+u | kill-line is what every line editor has trained people to expect on that key. HalfPageUp keeps PageUp alone so the two do not fight. |
| ComposerAction::RemoveLastAttachment | ctrl+x then a | a chord, because ctrl+backspace is delete-word everywhere and every plain key in the composer is text. the prefix does nothing on its own, and a letter that runs no chord says so instead of landing in the box. |
| ChannelListAction::CopyChannelId | ctrl+x then c | Concord copies a channel's id from its context menu; janem has no context menu, so the chord that already exists for taking a file off a message carries it too, and the notice names the channel. |
| ChannelListAction::FilterChannels | ctrl+f | Concord has no default for this one. ctrl+f is the find key in every other list in janem's family, and the prompt it opens is the one that already takes a line and gives it back. |
