# Concord's actions against janem's keys

Made from `src/tui/keybindings/actions.rs` in the reference (v2.8.0, 79cc3c4) and
`crates/janem-tui/src/keymap.rs` as of UI pass 3. Concord names an action for every area of its
screen; janem keeps one flat table of 70 bindings. This says, for each of Concord's action
names, whether janem does that thing and how. `gap` means janem has nothing for it, not
that the name is spelled differently.

## Gaps, alphabetical

The ones a person reaches for are done: the viewer's link, save, play and zoom keys, the
editor and the clipboard in the composer, half a page in the message view, and pinning in
the emoji picker. What is left is below.

- Activate
- ActivateShortcut
- AdjustSelected
- AdjustVolume
- ClearInput
- CommitFilter
- EditText
- JumpTop
- Navigate
- OpenFocusedPaneFilter
- RemoveLastAttachment
- Save
- Scroll
- ScrollHorizontalLeft
- ScrollHorizontalRight
- ScrollViewportDown
- ScrollViewportUp
- StartFilter
- StartOrCommitEdit
- ToggleEmojiPin
- ToggleReplyPing
- ToggleSelected
- ToggleShortcut
- Translate

## Everything, by area

### DefaultKeymapChord

| Concord action | how janem does it | note |
| --- | --- | --- |
| Leader | helper | a chord, not an action |
| Char | helper | a chord, not an action |
| Ctrl | helper | a chord, not an action |
| Key | helper | a chord, not an action |
| ModifiedKey | helper | a chord, not an action |

### PopupKeymapScope

| Concord action | how janem does it | note |
| --- | --- | --- |
| Selectable | helper | a popup scope |
| Scrollable | helper | a popup scope |
| FilterableScrollable | helper | a popup scope |
| Confirmation | helper | a popup scope |

### SelectionAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Next | binding | down |
| Previous | binding | up |

### SelectionKeySet

| Concord action | how janem does it | note |
| --- | --- | --- |
| TextSafe | helper | a key set |
| Navigation | helper | a key set |

### ScrollAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Down | helper | a scroll direction |
| Up | helper | a scroll direction |

### DashboardAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Select | binding | down / up, per pane |
| MessageShortcut | binding | message |
| Back | binding | dismiss |
| Quit | binding | quit |
| StartComposer | binding | compose |
| FocusPane | binding | pane |
| CycleFocusForward | binding | pane_next |
| CycleFocusBackward | binding | pane_prev |
| OpenFocusedPaneFilter | gap |  |
| ResizePaneLeft | binding | pane_wider / pane_narrower |
| ResizePaneRight | binding | pane_wider / pane_narrower |
| HalfPageDown | binding | half_page_down |
| HalfPageUp | binding | half_page_up |
| JumpTop | gap |  |
| JumpBottom | binding | newest |
| ScrollViewportDown | gap |  |
| ScrollViewportUp | gap |  |
| ScrollHorizontalLeft | gap |  |
| ScrollHorizontalRight | gap |  |
| ActivateFocused | binding | open_selected |

### ProfilePopupTabAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Global | screen | profile tab |
| Guild | screen | profile tab |

### ChannelSwitcherAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Select | binding | down / up, per pane |
| Close | binding | dismiss |
| ActivateSelected | binding | open_selected |
| MoveQueryCursorLeft | inside the input | left arrow |
| MoveQueryCursorRight | inside the input | right arrow |
| DeleteQueryChar | inside the input | backspace |
| InsertQueryChar | inside the input | typed |

### NotificationInboxAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Select | binding | down / up, per pane |
| SwitchTab | binding | pane_next |
| ActivateSelected | binding | open_selected |
| MarkSelectedRead | binding | acknowledge |
| MarkAllRead | binding | acknowledge |

### NotificationInboxActionKind

| Concord action | how janem does it | note |
| --- | --- | --- |
| MarkRead | binding | acknowledge |
| MarkAllRead | binding | acknowledge |

### SearchPopupAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Select | binding | down / up, per pane |
| Page | binding | half_page_down / half_page_up |
| Close | binding | dismiss |
| ActivateSelected | binding | open_selected |
| NextField | inside the input | tab |
| PreviousField | inside the input | shift-tab |
| MoveCursorLeft | inside the input | left arrow |
| MoveCursorRight | inside the input | right arrow |
| DeleteChar | inside the input | backspace |
| InsertChar | inside the input | typed |

### PopupListAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Select | binding | down / up, per pane |
| ActivateSelected | binding | open_selected |
| ActivateShortcut | gap |  |

### AttachmentViewerAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Previous | binding | up |
| Next | binding | down |
| OpenSelected | binding | open_selected |
| CopyUrl | binding | viewer_copy_url |
| PlaySelected | binding | viewer_play |
| DownloadSelected | binding | viewer_save |
| ToggleZoom | binding | zoom_toggle |
| ZoomIn | binding | zoom_in |
| ZoomOut | binding | zoom_out |

### ProfilePopupAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Close | binding | dismiss |
| Scroll | gap |  |
| NextField | inside the input | tab |
| PreviousField | inside the input | shift-tab |
| SwitchTab | binding | pane_next |
| StartOrCommitEdit | gap |  |
| PasteClipboard | binding | paste_clipboard, in the status prompt |
| Save | gap |  |
| SignOut | binding | settings |
| EditText | gap |  |
| InsertChar | inside the input | typed |

### PaneFilterAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Select | binding | down / up, per pane |
| Close | binding | dismiss |
| Confirm | inside the input | enter |
| DeleteChar | inside the input | backspace |
| MoveCursorLeft | inside the input | left arrow |
| MoveCursorRight | inside the input | right arrow |
| MoveCursorHome | inside the input | home |
| MoveCursorEnd | inside the input | end |
| Ignore | inside the input | anything else |
| InsertChar | inside the input | typed |

### EmojiReactionPickerAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Select | binding | down / up, per pane |
| StartFilter | gap |  |
| CommitFilter | gap |  |
| DeleteFilterChar | inside the input | backspace |
| InsertFilterChar | inside the input | typed |
| ActivateSelected | binding | open_selected |
| ActivateShortcut | gap |  |
| TogglePinned | binding | pin_emoji |

### PollVotePickerAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Select | binding | down / up, per pane |
| ToggleSelected | gap |  |
| Submit | binding | send |
| ToggleShortcut | gap |  |

### ReactionUsersPopupAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Back | binding | dismiss |
| Activate | gap |  |
| Navigate | gap |  |

### OptionsCategoryShortcut

| Concord action | how janem does it | note |
| --- | --- | --- |
| Display | helper | an options category |
| Composer | helper | an options category |
| Notifications | helper | an options category |
| Voice | helper | an options category |

### OptionsPopupAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Close | binding | dismiss |
| OpenCategory | binding | settings |
| Select | binding | down / up, per pane |
| ToggleSelected | gap |  |
| AdjustSelected | gap |  |

### VoiceParticipantAudioPopupAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Select | binding | down / up, per pane |
| AdjustVolume | gap |  |
| ToggleMuted | binding | voice_mute |

### ComposerAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| OpenGifPicker | binding | gifs |
| OpenInEditor | binding | open_in_editor |
| OpenFilePicker | binding | attach |
| PasteClipboard | binding | paste_clipboard |
| InsertNewline | binding | newline |
| Submit | binding | send |
| Close | binding | dismiss |
| ClearInput | gap |  |
| RemoveLastAttachment | gap |  |
| Translate | gap |  |
| EditText | gap |  |
| ToggleReplyPing | gap |  |
| InsertChar | inside the input | typed |
| Ignore | inside the input | anything else |

### ComposerCompletionAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Select | binding | down / up, per pane |
| Confirm | inside the input | enter |
| Cancel | binding | dismiss |
| ToggleEmojiPin | gap |  |
| FallThrough | inside the input | anything else |

### LoginGlobalAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Cancel | binding | dismiss |

### LoginModeSelectAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| StartToken | screen | login |
| StartPassword | screen | login |
| StartQr | screen | login |
| Cancel | binding | dismiss |

### LoginTextInputAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Submit | binding | send |
| Back | binding | dismiss |
| DeletePreviousChar | inside the input | backspace |
| InsertChar | inside the input | typed |
| Ignore | inside the input | anything else |

### LoginPasswordInputAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Submit | binding | send |
| SwitchField | screen | login |
| Back | binding | dismiss |
| DeletePreviousChar | inside the input | backspace |
| InsertChar | inside the input | typed |
| Ignore | inside the input | anything else |

### LoginMfaSelectAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Choose | screen | login |
| Back | binding | dismiss |
| Ignore | inside the input | anything else |

### LoginBusyAction

| Concord action | how janem does it | note |
| --- | --- | --- |
| Cancel | binding | dismiss |
| Ignore | inside the input | anything else |

## Counts

- Concord action names: 161
- janem bindings: 70
- gaps: 24
