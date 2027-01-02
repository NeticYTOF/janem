//! every key that means the same thing on every screen, in a file you can edit.
//!
//! these are the bindings the help overlay lists: moving, panes, messages, and the
//! app keys. keys that only mean something inside a text box or an overlay stay
//! fixed, because changing them would break typing.
//!
//! the file sits next to the config, at `<config>/janem/keymap.toml`. a missing
//! file is written out with every default in it on first start, so there is always
//! something to edit. a file that names only some bindings keeps the defaults for
//! the rest, and an empty list turns a binding off.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// something a key can do, whatever screen is showing
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Binding {
    /// leave janem
    Quit,
    /// start typing a message
    Compose,
    /// the parts of the settings down one side, or the headings over their rows
    SettingsParts,
    /// show the key list
    Help,
    /// open settings
    Settings,
    /// pick how janem looks
    Looks,
    NextLook,
    /// the command list
    Palette,
    /// jump to a channel
    Switcher,
    /// mentions and unreads
    Inbox,
    /// one row down
    MoveDown,
    /// one row up
    MoveUp,
    /// the next pane
    PaneNext,
    /// the pane before
    PanePrev,
    /// open what is selected
    Open,
    /// open the row the cursor is on, in the rail or the list
    OpenSelected,
    /// react to the selected message
    React,
    /// the pins in this channel
    Pins,
    /// search this channel
    Search,
    /// find a gif to send
    Gifs,
    /// join or leave a voice channel
    Voice,
    /// mute or unmute the person picked in the call
    VoiceMute,
    /// deafen or undeafen yourself, which silences the call both ways
    VoiceDeafen,
    /// turn the person picked in the call up
    VoiceLouder,
    /// turn the person picked in the call down
    VoiceQuieter,
    /// pick the next person in the call
    VoiceNext,
    /// pick the previous person in the call
    VoicePrev,
    /// make the list the cursor is in wider
    PaneWider,
    /// make the list the cursor is in narrower
    PaneNarrower,
    /// hide the list the keys are in, or bring it back
    PaneHide,
    /// draw the whole screen again, for when a terminal has been written over
    Redraw,
    /// start or stop sharing the screen into the call
    ShareScreen,
    /// start or stop sending the camera into the call
    Camera,
    /// turn the room filter on or off in a call
    NoiseFilter,
    /// pick a file to send with the next message
    AttachFile,
    /// filter a forum's posts by one of its tags
    ForumFilter,
    /// make a watched share big, or small again
    PreviewBig,
    /// load more members
    MembersMore,
    /// mark this server read
    Acknowledge,
    /// follow the thread under the keys, or stop following it
    FollowThread,
    /// hush the server or channel under the keys for a while
    MuteChannel,
    /// close the thread under the keys
    CloseThread,
    ArchivedThreads,
    ReadChannel,
    LeaveServer,
    ServerNews,
    LockThread,
    /// pin the post under the keys in the forum it is in, or take the pin off
    PinPost,
    /// move the person under the keys in a call to another room
    MoveToRoom,
    /// the news levels for the thread under the keys
    ThreadNews,
    /// the mentions that came in while nobody was looking
    MentionsInbox,
    DeleteThread,
    QuietThread,
    ServerLevels,
    ServerMute,
    ServerDeafen,
    Disconnect,
    RingAgain,
    ThreadPace,
    /// take the row under the cursor off the list it is in. a key of one overlay's own: it is
    /// read only while that overlay is open, so delete out in the lists is still free
    ForgetRow,
    /// tick the answer under the cursor in a poll's list, without sending it
    TickPoll,
    /// ask the other half of your own card: the account's fields, or this server's
    OtherHalf,
    /// take the finished rows off the downloads list. a key of that list's own, so delete
    /// out in the lists is still free, and the inbox's delete is a key of its own
    ClearFinished,
    /// ask the other question a list can answer: the server or one channel in the thread
    /// list, everywhere or one server in the inbox, and the channel, the server or the
    /// people in the search box. a key of those lists' own
    Narrow,
    /// the other answer to a question waiting to be answered. a key of that list's own: the
    /// two answers are the list, so tab walks them rather than the rows
    AnswerNext,
    /// open your own card, the one that says what your name, bio and picture are
    OwnProfile,
    /// start a thread on the selected message
    ThreadNew,
    /// open the thread on the selected message
    ThreadOpen,
    /// every active thread in this server
    Threads,
    /// rename the open thread, or archive it
    ThreadEdit,
    /// the files janem has fetched, and where each one got to
    Downloads,
    /// what the client thinks it is doing, for when something looks wrong
    Debug,
    /// draw the picture on the selected message across the pane
    ViewAttachment,
    /// the rail's folders, to name them
    Folders,
    /// put the server under the cursor in a folder, or take it out
    MoveToFolder,
    /// open the folder under the cursor to show the servers in it, or close it again
    FoldFolder,
    /// who is sharing a screen or showing a camera here
    Streams,
    /// everyone in the call, and how loud each one is
    CallAudio,
    /// narrow the channel list to what matches
    PaneFilter,
    /// edit your own message
    MessageEdit,
    /// delete your own message
    MessageDelete,
    /// reply to the selected message
    MessageReply,
    /// back one step
    Dismiss,
    /// open the leader window, a short list of single keys
    Leader,
    /// hold to talk: open the microphone while held, or toggle it where the terminal
    /// cannot report a release
    PushToTalk,
    /// the sticker picker
    Stickers,
    /// put the cursor on the first message that arrived since the last visit
    JumpUnread,
    /// put the cursor on the newest message, so a list read from the middle of it can
    /// be left at the end with one key
    Newest,
    /// fold the category the cursor is in shut, and open it again
    Fold,
    /// send what is in the composer
    Send,
    /// put a line break in the composer instead of sending
    Newline,
    /// take the suggestion under the cursor
    Complete,
    /// the suggestion after this one
    SuggestNext,
    /// the suggestion before this one
    SuggestPrev,
    /// half a page further down the conversation, or a list
    HalfPageDown,
    /// half a page further up it
    HalfPageUp,
    /// write what is in the composer in the editor this machine is set up with
    OpenInEditor,
    /// put what is on the clipboard in the composer
    PasteClipboard,
    /// empty the box without sending it
    ClearInput,
    /// take the last file off the message being written
    RemoveLastAttachment,
    /// put the id of the channel being read on the clipboard
    CopyChannelId,
    /// keep the emoji under the cursor at the top of the picker, or let it go
    PinEmoji,
    /// mark, mute, leave: what can be done to the thing under the keys
    RowActions,
    /// the channel above, from wherever the keys are
    ChannelPrev,
    /// the channel below, from wherever the keys are
    ChannelNext,
    /// the next channel with something new in it, in any server
    NextUnread,
    /// the channel that was being read before this one
    Back,
    /// put the link to the file in the viewer on the clipboard
    ViewerCopyUrl,
    /// save the file in the viewer where the browser would
    ViewerSave,
    /// play the file in the viewer, or open it, outside janem
    ViewerPlay,
    /// look closer at the picture in the viewer
    ZoomIn,
    /// step back from it
    ZoomOut,
    /// go between the whole picture and a close look
    ZoomToggle,
}

/// what the letters typed after the leader so far mean
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaderStep {
    /// a whole chord, and the action it runs
    Run(Binding),
    /// the start of a longer chord, so the window waits for the next letter
    Waiting,
    /// nothing starts like that
    Nothing,
}

/// the keys the leader window starts with: one letter for the things a chat client is
/// used for all day, so none of them needs a chord of its own
const DEFAULT_LEADER: &[(char, Binding)] = &[
    ('g', Binding::Switcher),
    ('i', Binding::Inbox),
    ('k', Binding::Palette),
    ('s', Binding::Settings),
    ('v', Binding::Voice),
    ('p', Binding::Pins),
    ('t', Binding::ThreadNew),
    ('r', Binding::React),
    ('/', Binding::Search),
    ('?', Binding::Help),
    ('q', Binding::Quit),
    // a redraw is worth a chord of its own: the key it has is two fingers on a keyboard that
    // has a ctrl, and a screen that came out wrong is the one moment somebody is not typing
    ('l', Binding::Redraw),
];

impl Binding {
    /// every binding, in the order the help overlay shows them
    pub const ALL: [Binding; 113] = [
        Binding::RemoveLastAttachment,
        Binding::CopyChannelId,
        Binding::MoveDown,
        Binding::MoveUp,
        Binding::PaneNext,
        Binding::PanePrev,
        Binding::PaneWider,
        Binding::PaneNarrower,
        Binding::PaneHide,
        Binding::Open,
        Binding::OpenSelected,
        Binding::React,
        Binding::ThreadOpen,
        Binding::ThreadNew,
        Binding::Threads,
        Binding::ThreadEdit,
        Binding::Downloads,
        Binding::Debug,
        Binding::ViewAttachment,
        Binding::Folders,
        Binding::MoveToFolder,
        Binding::FoldFolder,
        Binding::Streams,
        Binding::CallAudio,
        Binding::PaneFilter,
        Binding::MessageReply,
        Binding::MessageEdit,
        Binding::MessageDelete,
        Binding::Pins,
        Binding::Acknowledge,
        Binding::FollowThread,
        Binding::MuteChannel,
        Binding::CloseThread,
        Binding::ArchivedThreads,
        Binding::ReadChannel,
        Binding::LeaveServer,
        Binding::ServerNews,
        Binding::LockThread,
        Binding::PinPost,
        Binding::MoveToRoom,
        Binding::ThreadNews,
        Binding::MentionsInbox,
        Binding::DeleteThread,
        Binding::QuietThread,
        Binding::ServerLevels,
        Binding::ServerMute,
        Binding::ServerDeafen,
        Binding::Disconnect,
        Binding::RingAgain,
        Binding::ThreadPace,
        Binding::ForgetRow,
        Binding::TickPoll,
        Binding::OtherHalf,
        Binding::ClearFinished,
        Binding::Narrow,
        Binding::AnswerNext,
        Binding::OwnProfile,
        Binding::MembersMore,
        Binding::Compose,
        Binding::Search,
        Binding::Gifs,
        Binding::Voice,
        Binding::VoiceMute,
        Binding::VoiceDeafen,
        Binding::VoiceLouder,
        Binding::VoiceQuieter,
        Binding::VoiceNext,
        Binding::VoicePrev,
        Binding::ShareScreen,
    Binding::SettingsParts,
        Binding::Camera,
        Binding::NoiseFilter,
        Binding::AttachFile,
        Binding::ForumFilter,
        Binding::PreviewBig,
        Binding::Switcher,
        Binding::Palette,
        Binding::Inbox,
        Binding::Settings,
        Binding::Looks,
        Binding::NextLook,
        Binding::Help,
        Binding::Dismiss,
        Binding::Leader,
        Binding::PushToTalk,
        Binding::Stickers,
        Binding::JumpUnread,
        Binding::Newest,
        Binding::Fold,
        Binding::Send,
        Binding::Newline,
        Binding::Complete,
        Binding::SuggestNext,
        Binding::SuggestPrev,
        Binding::OpenInEditor,
        Binding::PasteClipboard,
        Binding::ClearInput,
        Binding::HalfPageDown,
        Binding::HalfPageUp,
        Binding::PinEmoji,
        Binding::RowActions,
        Binding::ChannelPrev,
        Binding::ChannelNext,
        Binding::NextUnread,
        Binding::Back,
        Binding::ViewerCopyUrl,
        Binding::ViewerSave,
        Binding::ViewerPlay,
        Binding::ZoomIn,
        Binding::ZoomOut,
        Binding::ZoomToggle,
        Binding::Redraw,
        Binding::Quit,
    ];

    /// the name this binding has in the file, which is also what docs call it
    pub const fn name(self) -> &'static str {
        match self {
            Binding::Quit => "quit",
            Binding::Compose => "compose",
            Binding::Help => "help",
            Binding::Settings => "settings",
            Binding::Looks => "looks",
            Binding::NextLook => "next_look",
            Binding::Palette => "palette",
            Binding::Switcher => "switcher",
            Binding::Inbox => "inbox",
            Binding::MoveDown => "move_down",
            Binding::MoveUp => "move_up",
            Binding::PaneNext => "pane_next",
            Binding::PanePrev => "pane_prev",
            Binding::Open => "open",
            Binding::OpenSelected => "open_selected",
            Binding::React => "react",
            Binding::Pins => "pins",
            Binding::Search => "search",
            Binding::Gifs => "gifs",
            Binding::Voice => "voice",
        Binding::VoiceMute => "voice-mute",
        Binding::VoiceDeafen => "voice-deafen",
        Binding::VoiceLouder => "voice-louder",
        Binding::VoiceQuieter => "voice-quieter",
        Binding::VoiceNext => "voice-next",
        Binding::VoicePrev => "voice-prev",
        Binding::PaneWider => "pane-wider",
        Binding::PaneNarrower => "pane-narrower",
        Binding::PaneHide => "pane-hide",
        Binding::ShareScreen => "share-screen",
        Binding::SettingsParts => "settings-parts",
        Binding::Camera => "camera",
        Binding::NoiseFilter => "noise",
        Binding::AttachFile => "attach",
        Binding::ForumFilter => "forum-filter",
        Binding::PreviewBig => "preview-big",
            Binding::MembersMore => "members_more",
            Binding::Acknowledge => "acknowledge",
        Binding::FollowThread => "follow_thread",
        Binding::MuteChannel => "mute_channel",
        Binding::CloseThread => "close_thread",
        Binding::ArchivedThreads => "archived_threads",
        Binding::ReadChannel => "read_channel",
        Binding::LeaveServer => "leave_server",
        Binding::ServerNews => "server_news",
        Binding::LockThread => "lock_thread",
        Binding::PinPost => "pin_post",
        Binding::MoveToRoom => "move_to_room",
        Binding::ThreadNews => "thread_news",
        Binding::MentionsInbox => "mentions_inbox",
        Binding::DeleteThread => "delete_thread",
        Binding::QuietThread => "quiet_thread",
        Binding::ServerLevels => "server_levels",
        Binding::ServerMute => "server_mute",
        Binding::ServerDeafen => "server_deafen",
        Binding::Disconnect => "disconnect",
        Binding::RingAgain => "ring_again",
        Binding::ThreadPace => "thread_pace",
        Binding::ForgetRow => "forget_row",
        Binding::TickPoll => "tick_poll",
        Binding::OtherHalf => "other_half",
        Binding::ClearFinished => "clear_finished",
        Binding::Narrow => "narrow",
        Binding::AnswerNext => "answer_next",
        Binding::OwnProfile => "own_profile",
            Binding::ThreadNew => "thread_new",
            Binding::Threads => "threads",
            Binding::ThreadEdit => "thread_edit",
            Binding::Downloads => "downloads",
            Binding::Debug => "debug",
            Binding::ViewAttachment => "view_attachment",
            Binding::Folders => "folders",
            Binding::MoveToFolder => "move_to_folder",
            Binding::FoldFolder => "fold_folder",
            Binding::Streams => "streams",
            Binding::CallAudio => "call_audio",
            Binding::PaneFilter => "pane_filter",
            Binding::ThreadOpen => "thread_open",
            Binding::MessageEdit => "message_edit",
            Binding::MessageDelete => "message_delete",
            Binding::MessageReply => "message_reply",
            Binding::Dismiss => "dismiss",
            Binding::Leader => "leader",
            Binding::PushToTalk => "push_to_talk",
            Binding::Stickers => "stickers",
            Binding::JumpUnread => "jump_unread",
        Binding::Newest => "newest",
        Binding::Fold => "fold",
            Binding::Send => "send",
            Binding::Newline => "newline",
            Binding::Complete => "complete",
            Binding::SuggestNext => "suggest_next",
            Binding::SuggestPrev => "suggest_prev",
            Binding::HalfPageDown => "half_page_down",
            Binding::HalfPageUp => "half_page_up",
            Binding::OpenInEditor => "open_in_editor",
            Binding::PasteClipboard => "paste_clipboard",
            Binding::ClearInput => "clear_input",
        Binding::RemoveLastAttachment => "remove_last_attachment",
        Binding::CopyChannelId => "copy_channel_id",
            Binding::PinEmoji => "pin_emoji",
            Binding::RowActions => "row_actions",
            Binding::ChannelPrev => "channel_prev",
            Binding::ChannelNext => "channel_next",
            Binding::NextUnread => "next_unread",
            Binding::Back => "back",
            Binding::ViewerCopyUrl => "viewer_copy_url",
            Binding::ViewerSave => "viewer_save",
            Binding::ViewerPlay => "viewer_play",
            Binding::ZoomIn => "zoom_in",
            Binding::ZoomOut => "zoom_out",
            Binding::ZoomToggle => "zoom_toggle",
            Binding::Redraw => "redraw",
        }
    }

    /// the words the help overlay puts next to the keys
    pub const fn label(self) -> &'static str {
        match self {
            Binding::Quit => "quit",
            Binding::Compose => "type a message",
            Binding::Help => "this list",
            Binding::Settings => "settings",
            Binding::Looks => "change the theme",
            Binding::NextLook => "next theme",
            Binding::Palette => "all commands",
            Binding::Switcher => "go to a channel",
            Binding::Inbox => "notifications",
            Binding::MoveDown => "down",
            Binding::MoveUp => "up",
            Binding::PaneNext => "next pane",
            Binding::PanePrev => "pane before",
            Binding::Open => "open what is selected",
            Binding::OpenSelected => "open it",
            Binding::React => "react",
            Binding::Pins => "pins in this channel",
            Binding::Search => "search this channel",
            Binding::Gifs => "find a gif",
            Binding::Voice => "join or leave voice",
        Binding::VoiceMute => "mute or unmute the person picked in the call",
        Binding::VoiceDeafen => "deafen or undeafen yourself",
        Binding::VoiceLouder => "turn the person picked in the call up",
        Binding::VoiceQuieter => "turn the person picked in the call down",
        Binding::VoiceNext => "pick the next person in the call",
        Binding::VoicePrev => "pick the previous person in the call",
        Binding::PaneWider => "widen the list you are in",
        Binding::PaneHide => "hide this list, or bring it back",
        Binding::PaneNarrower => "narrow the list you are in",
        Binding::ShareScreen => "share your screen, or stop sharing",
        Binding::SettingsParts => "the settings parts down one side, or the headings over the rows",
        Binding::Camera => "send your camera, or stop sending",
        Binding::NoiseFilter => "turn the room filter on or off in a call",
        Binding::AttachFile => "pick a file to send with the next message",
        Binding::RemoveLastAttachment => "take the last file off the message",
        Binding::CopyChannelId => "put this channel's id on the clipboard",
        Binding::ForumFilter => "filter a forum's posts by one of its tags",
        Binding::PreviewBig => "make a watched share big, or small",
            Binding::MembersMore => "load more members",
            Binding::Acknowledge => "mark this server read",
        Binding::FollowThread => "follow this thread, or stop following",
        Binding::MuteChannel => "hush the server or channel under the keys",
        Binding::CloseThread => "close the thread under the keys",
        Binding::ArchivedThreads => "the closed threads in this channel",
        Binding::ReadChannel => "mark this channel read",
        Binding::LeaveServer => "leave the server, after asking",
        Binding::ServerNews => "turn the server's news off, or back on",
        Binding::LockThread => "lock the thread, or open it again",
        Binding::PinPost => "pin the post in its forum, or unpin it",
        Binding::MoveToRoom => "move this person to another room",
        Binding::ThreadNews => "the news levels for the thread under the keys",
        Binding::MentionsInbox => "the mentions that came in while you were away",
        Binding::DeleteThread => "delete the thread, after asking",
        Binding::QuietThread => "close the thread after a quiet spell",
        Binding::ServerLevels => "say how much of the server's news to get",
        Binding::ServerMute => "server mute this person in the call",
        Binding::ServerDeafen => "server deafen the person under the keys",
        Binding::Disconnect => "disconnect this person from the call",
        Binding::RingAgain => "ring the call being read again",
        Binding::ThreadPace => "set how slowly the thread takes messages",
        Binding::ForgetRow => "take this row off the list",
        Binding::TickPoll => "tick this answer, without sending it",
        Binding::OtherHalf => "ask the other half of your card",
        Binding::ClearFinished => "take the finished rows off the downloads list",
        Binding::Narrow => "ask the other question this list can answer",
        Binding::AnswerNext => "the other answer to this question",
        Binding::OwnProfile => "your own card, and what it lets you change",
            Binding::ThreadNew => "start a thread",
            Binding::Threads => "every active thread in this server",
            Binding::ThreadEdit => "rename the open thread, or archive it",
            Binding::Downloads => "the files janem fetched, and where they went",
            Binding::Debug => "what janem thinks it is doing",
            Binding::ViewAttachment => "draw this picture across the pane",
            Binding::Folders => "name the folders the servers are grouped in",
            Binding::MoveToFolder => "put this server in a folder, or take it out",
            Binding::FoldFolder => "open or close the folder this server is in",
            Binding::Streams => "who is sharing a screen or a camera",
            Binding::CallAudio => "how loud each person in the call is",
            Binding::PaneFilter => "narrow the channel list to what matches",
            Binding::ThreadOpen => "open the thread",
            Binding::MessageEdit => "edit your message",
            Binding::MessageDelete => "delete your message",
            Binding::MessageReply => "reply",
            Binding::Dismiss => "back one step",
            Binding::Leader => "the leader window: one key, then one letter",
            Binding::PushToTalk => "hold to talk in a call",
            Binding::Stickers => "send a sticker",
            Binding::JumpUnread => "jump to the first message you have not read",
        Binding::Newest => "jump to the newest message",
        Binding::Fold => "fold this category, or open it again",
            Binding::Send => "send what is in the box",
            Binding::Newline => "start a new line instead of sending",
            Binding::Complete => "take the suggestion picked",
            Binding::SuggestNext => "the suggestion after this one",
            Binding::SuggestPrev => "the suggestion before this one",
            Binding::HalfPageDown => "half a page down",
            Binding::HalfPageUp => "half a page up",
            Binding::OpenInEditor => "write it in your editor",
            Binding::PasteClipboard => "paste the clipboard",
            Binding::ClearInput => "empty the box without sending it",
            Binding::PinEmoji => "keep this emoji on top, or let it go",
            Binding::RowActions => "mark, mute or leave what is under the keys",
            Binding::ChannelPrev => "the channel above, even while typing",
            Binding::ChannelNext => "the channel below, even while typing",
            Binding::NextUnread => "the next channel with something new",
            Binding::Back => "back to the channel you were just in",
            Binding::ViewerCopyUrl => "copy the link to this file",
            Binding::ViewerSave => "save this file",
            Binding::ViewerPlay => "play it, or open it outside janem",
            Binding::ZoomIn => "look closer",
            Binding::ZoomOut => "step back",
            Binding::ZoomToggle => "the whole picture, or a close look",
            Binding::Redraw => "draw the screen again",
        }
    }

    /// the heading this binding is listed under
    pub const fn group(self) -> &'static str {
        match self {
            Binding::MoveDown
            | Binding::MoveUp
            | Binding::HalfPageDown
            | Binding::HalfPageUp => "move",
            Binding::PaneNext
            | Binding::PanePrev
            | Binding::PaneWider
            | Binding::PaneNarrower => "pane",
            Binding::React
            | Binding::ThreadOpen
            | Binding::ThreadNew
            | Binding::ThreadEdit
            | Binding::FollowThread
            | Binding::MessageReply
            | Binding::MessageEdit
            | Binding::MessageDelete
            | Binding::Pins => "message",
            Binding::Acknowledge
            | Binding::MembersMore
            | Binding::JumpUnread
            | Binding::Newest
            | Binding::Fold
            | Binding::CopyChannelId
            | Binding::MuteChannel => "channel",
            Binding::CloseThread => "thread",
            Binding::LockThread => "thread",
        Binding::PinPost => "thread",
        Binding::MoveToRoom => "channel",
        Binding::ThreadNews => "thread",
        Binding::MentionsInbox => "channel",
            Binding::DeleteThread => "thread",
            Binding::QuietThread => "thread",
            Binding::ServerLevels => "channel",
            Binding::ServerMute => "channel",
            Binding::ServerDeafen => "channel",
            Binding::Disconnect => "channel",
            Binding::RingAgain => "channel",
            Binding::ThreadPace => "thread",
            Binding::ArchivedThreads => "channel",
            Binding::ReadChannel => "channel",
            Binding::LeaveServer => "channel",
            Binding::ServerNews => "channel",
            Binding::ForgetRow => "inbox",
            Binding::TickPoll => "poll",
            Binding::OtherHalf => "you",
            Binding::ClearFinished => "downloads",
            Binding::Narrow => "list",
            Binding::AnswerNext => "list",
            // your card is not about the message, the channel or the thread under the
            // keys: it is about the account, so it is listed on its own
            Binding::OwnProfile => "you",
            Binding::Send
            | Binding::Newline
            | Binding::Complete
            | Binding::SuggestNext
            | Binding::SuggestPrev
            | Binding::OpenInEditor
            | Binding::PasteClipboard
            | Binding::RemoveLastAttachment => "composer",
            Binding::PinEmoji => "emoji",
            Binding::ViewerCopyUrl
            | Binding::ViewerSave
            | Binding::ViewerPlay
            | Binding::ZoomIn
            | Binding::ZoomOut
            | Binding::ZoomToggle => "viewer",
            _ => "any",
        }
    }

    /// the overlays a binding belongs to, when it means nothing anywhere else
    ///
    /// a key with a scope is read only while that overlay is open, so the same key can do
    /// another thing out in the lists, and the file writes it where it belongs
    pub const fn scopes(self) -> &'static [&'static str] {
        match self {
            Binding::ForgetRow => &["inbox", "answers"],
            Binding::TickPoll => &["poll"],
            Binding::OtherHalf => &["profile"],
            Binding::ClearFinished => &["downloads"],
            Binding::Narrow => &["threads", "inbox", "search"],
            Binding::AnswerNext => &["rowactions"],
            _ => &[],
        }
    }

    /// whether this binding fires inside the composer, where a letter is text
    ///
    /// the composer's own keys are only ever read while typing, so they do not clash
    /// with the same key opening something out in the lists. esc is the one key that
    /// does both, since it leaves the composer as well as closing a popup
    pub const fn in_composer(self) -> bool {
        matches!(
            self,
            Binding::Send
                | Binding::Newline
                | Binding::Complete
                | Binding::SuggestNext
                | Binding::SuggestPrev
                | Binding::OpenInEditor
                | Binding::PasteClipboard
                | Binding::ClearInput
                | Binding::RemoveLastAttachment
                | Binding::Dismiss
        )
    }

    /// whether this binding is only read while the picture viewer is up
    pub const fn viewer_only(self) -> bool {
        matches!(
            self,
            Binding::ViewerCopyUrl
                | Binding::ViewerSave
                | Binding::ViewerPlay
                | Binding::ZoomIn
                | Binding::ZoomOut
                | Binding::ZoomToggle
        )
    }

    /// whether this binding fires in the picture viewer, which has a file up and no list,
    /// so its letters mean things to do to the file
    pub const fn in_viewer(self) -> bool {
        self.viewer_only()
            || matches!(
                self,
                Binding::MoveDown
                    | Binding::MoveUp
                    | Binding::PaneNext
                    | Binding::PanePrev
                    | Binding::OpenSelected
                    | Binding::Dismiss
            )
    }

    /// whether this binding fires in the emoji picker, where letters are the filter
    pub const fn in_emoji_picker(self) -> bool {
        matches!(self, Binding::PinEmoji | Binding::Open | Binding::Dismiss)
            || matches!(self, Binding::HalfPageDown | Binding::HalfPageUp)
    }

    /// whether this binding fires out in the panes and the popups
    pub const fn in_lists(self) -> bool {
        !matches!(
            self,
            Binding::Send
                | Binding::Newline
                | Binding::Complete
                | Binding::SuggestNext
                | Binding::SuggestPrev
                | Binding::OpenInEditor
                | Binding::PasteClipboard
                | Binding::PinEmoji
        ) && !self.viewer_only()
    }

    /// the binding a name refers to, for reading the file
    pub fn from_name(name: &str) -> Option<Self> {
        // both sides are folded, so a name written with a dash or an underscore reads
        // the same, which matters now that some names are two words
        let name = name.trim().to_ascii_lowercase().replace('-', "_");
        Binding::ALL
            .into_iter()
            .find(|binding| binding.name().to_ascii_lowercase().replace('-', "_") == name)
    }
}

/// one key press: a code, and the modifiers that are not implied by the code
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    /// which key
    pub code: KeyCode,
    /// was ctrl held
    pub ctrl: bool,
    /// was alt held
    pub alt: bool,
}

impl Key {
    /// a plain key, no modifiers
    pub const fn plain(code: KeyCode) -> Self {
        Self { code, ctrl: false, alt: false }
    }

    /// does this binding fire for this press
    ///
    /// shift is not compared, because crossterm already folds it into the
    /// character: shift+a arrives as a capital `A`, and that is how it is written
    /// in the file too
    pub fn matches(&self, event: &KeyEvent) -> bool {
        let ctrl = event.modifiers.contains(KeyModifiers::CONTROL);
        let alt = event.modifiers.contains(KeyModifiers::ALT);
        if ctrl != self.ctrl || alt != self.alt {
            return false;
        }
        match (self.code, event.code) {
            (KeyCode::Char(mine), KeyCode::Char(theirs)) => mine == theirs,
            (mine, theirs) => mine == theirs,
        }
    }

    /// the press of this key, as the terminal would tell of it
    pub fn pressed(&self) -> KeyEvent {
        let mut held = KeyModifiers::NONE;
        held.set(KeyModifiers::CONTROL, self.ctrl);
        held.set(KeyModifiers::ALT, self.alt);
        KeyEvent::new(self.code, held)
    }

    /// how this key is written in the file and on screen
    pub fn label(&self) -> String {
        let mut out = String::new();
        if self.ctrl {
            out.push_str("ctrl+");
        }
        if self.alt {
            out.push_str("alt+");
        }
        out.push_str(&match self.code {
            KeyCode::Char(' ') => "space".to_owned(),
            KeyCode::Char(ch) => ch.to_string(),
            KeyCode::Enter => "enter".to_owned(),
            KeyCode::Tab => "tab".to_owned(),
            KeyCode::BackTab => "shift+tab".to_owned(),
            KeyCode::Esc => "esc".to_owned(),
            KeyCode::Backspace => "backspace".to_owned(),
            KeyCode::Delete => "delete".to_owned(),
            KeyCode::Insert => "insert".to_owned(),
            KeyCode::Up => "up".to_owned(),
            KeyCode::Down => "down".to_owned(),
            KeyCode::Left => "left".to_owned(),
            KeyCode::Right => "right".to_owned(),
            KeyCode::Home => "home".to_owned(),
            KeyCode::End => "end".to_owned(),
            KeyCode::PageUp => "pageup".to_owned(),
            KeyCode::PageDown => "pagedown".to_owned(),
            KeyCode::F(n) => format!("f{n}"),
            other => format!("{other:?}").to_lowercase(),
        });
        out
    }

    /// the press a person just made, written the way the file writes a key, so a chord can
    /// begin with a key that is not a letter
    pub fn written(event: &KeyEvent) -> String {
        Key {
            code: event.code,
            ctrl: event.modifiers.contains(KeyModifiers::CONTROL),
            alt: event.modifiers.contains(KeyModifiers::ALT),
        }
        .label()
    }

    /// read a key the way a person writes one: `j`, `enter`, `ctrl+k`, `shift+a`
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        // a lone plus is a key too, so only split when there is something after it
        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut rest = text;
        loop {
            let lower = rest.to_ascii_lowercase();
            if let Some(tail) = lower.strip_prefix("ctrl+") {
                if !tail.is_empty() {
                    ctrl = true;
                    rest = &rest[5..];
                    continue;
                }
            }
            if let Some(tail) = lower.strip_prefix("control+") {
                if !tail.is_empty() {
                    ctrl = true;
                    rest = &rest[8..];
                    continue;
                }
            }
            if let Some(tail) = lower.strip_prefix("alt+") {
                if !tail.is_empty() {
                    alt = true;
                    rest = &rest[4..];
                    continue;
                }
            }
            if let Some(tail) = lower.strip_prefix("option+") {
                if !tail.is_empty() {
                    alt = true;
                    rest = &rest[7..];
                    continue;
                }
            }
            // shift is folded into the character or the tab, the way crossterm
            // reports it, so it is read here and applied below
            if let Some(tail) = lower.strip_prefix("shift+") {
                if !tail.is_empty() {
                    shift = true;
                    rest = &rest[6..];
                    continue;
                }
            }
            break;
        }
        let code = match rest.to_ascii_lowercase().as_str() {
            "enter" | "return" => KeyCode::Enter,
            "tab" if shift => KeyCode::BackTab,
            "tab" => KeyCode::Tab,
            "shift+tab" | "backtab" => KeyCode::BackTab,
            "esc" | "escape" => KeyCode::Esc,
            "space" => KeyCode::Char(' '),
            "backspace" => KeyCode::Backspace,
            "delete" | "del" => KeyCode::Delete,
            "insert" | "ins" => KeyCode::Insert,
            "up" => KeyCode::Up,
            "down" => KeyCode::Down,
            "left" => KeyCode::Left,
            "right" => KeyCode::Right,
            "home" => KeyCode::Home,
            "end" => KeyCode::End,
            "pageup" | "pgup" => KeyCode::PageUp,
            "pagedown" | "pgdn" => KeyCode::PageDown,
            name => {
                let mut chars = rest.chars();
                let first = chars.next()?;
                if chars.next().is_some() {
                    // a function key, or a name nobody knows
                    if let Some(number) = name.strip_prefix('f') {
                        return number.parse::<u8>().ok().map(|n| Self { code: KeyCode::F(n), ctrl, alt });
                    }
                    return None;
                }
                // a capital is what shift and a letter arrive as
                KeyCode::Char(if shift { first.to_ascii_uppercase() } else { first })
            }
        };
        Some(Self { code, ctrl, alt })
    }
}

/// every binding and the keys that fire it
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keymap {
    bindings: BTreeMap<Binding, Vec<Key>>,
    /// the chords the leader window answers to, and what each one does. a chord is one
    /// letter, or several with a space between them, the way the file writes them
    leader: BTreeMap<String, Binding>,
    /// keys that open a chord: a key with a modifier held, then one letter. kept apart
    /// from the bindings so a prefix can never fire something on its own, and so a letter
    /// typed after one is read as the chord rather than as text
    chords: BTreeMap<(String, char), Binding>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self::defaults()
    }
}

impl Keymap {
    /// the bindings janem starts with
    pub fn defaults() -> Self {
        let mut bindings = BTreeMap::new();
        let mut set = |binding: Binding, keys: &[Key]| {
            bindings.insert(binding, keys.to_vec());
        };
        let plain = Key::plain;
        set(Binding::MoveDown, &[plain(KeyCode::Char('j')), plain(KeyCode::Down)]);
        set(Binding::MoveUp, &[plain(KeyCode::Char('k')), plain(KeyCode::Up)]);
        set(
            Binding::PaneNext,
            &[plain(KeyCode::Char('l')), plain(KeyCode::Right), plain(KeyCode::Tab)],
        );
        set(
            Binding::PanePrev,
            &[plain(KeyCode::Char('h')), plain(KeyCode::Left), plain(KeyCode::BackTab)],
        );
        set(Binding::Open, &[plain(KeyCode::Enter)]);
        set(Binding::OpenSelected, &[plain(KeyCode::Char('o'))]);
        set(Binding::React, &[plain(KeyCode::Char('r'))]);
        set(Binding::ThreadOpen, &[plain(KeyCode::Char('t'))]);
        set(Binding::ThreadNew, &[plain(KeyCode::Char('M'))]);
        // capital T: t opens the thread a message is in, T lists every thread there is,
        // so the two live on the same key the way g and G do
        set(Binding::Threads, &[plain(KeyCode::Char('T'))]);
        // e edits the message under the cursor, E edits the thread it is in
        set(Binding::ThreadEdit, &[plain(KeyCode::Char('E'))]);
        set(Binding::Downloads, &[plain(KeyCode::Char('D'))]);
        // capital I: i writes a message, I says what the client is doing
        set(Binding::Debug, &[plain(KeyCode::Char('I'))]);
        // o opens a file the way the operating system would, V draws a picture here
        set(Binding::ViewAttachment, &[plain(KeyCode::Char('V'))]);
        // F filters a forum's posts, so the folders take the key beside it
        set(Binding::Folders, &[plain(KeyCode::Char('N'))]);
        set(Binding::MoveToFolder, &[plain(KeyCode::Char('O'))]);
        // z folds a category of channels, so Z folds the folder the server is in
        set(Binding::FoldFolder, &[plain(KeyCode::Char('Z'))]);
        set(Binding::Streams, &[plain(KeyCode::Char('W'))]);
        set(Binding::CallAudio, &[plain(KeyCode::Char('L'))]);
        set(Binding::PaneFilter, &[Key { code: KeyCode::Char('f'), ctrl: true, alt: false }]);
        set(Binding::MessageReply, &[plain(KeyCode::Char('R'))]);
        set(Binding::MessageEdit, &[plain(KeyCode::Char('e'))]);
        set(Binding::MessageDelete, &[plain(KeyCode::Char('d'))]);
        set(Binding::Pins, &[plain(KeyCode::Char('P'))]);
        set(Binding::Acknowledge, &[plain(KeyCode::Char('A'))]);
        // delete takes a row off the list it is in, which only the inbox has a use for
        set(Binding::ForgetRow, &[plain(KeyCode::Delete)]);
        // space ticks an answer in a poll's list, which is the one place it means this
        set(Binding::TickPoll, &[plain(KeyCode::Char(' '))]);
        // tab asks the other half of your own card, which is the one place it means this
        set(Binding::OtherHalf, &[plain(KeyCode::Tab)]);
        // delete clears the finished rows off the downloads list, which is the one place it
        // means this. the inbox's delete is a key of its own with a different lifetime
        // behind it - that row is told to discord, a download row is only taken off the list
        set(Binding::ClearFinished, &[plain(KeyCode::Delete)]);
        // tab asks the other question a list can answer, which is the three lists that hold
        // two or three answers to their own
        set(Binding::Narrow, &[plain(KeyCode::Tab)]);
        // tab moves between the two answers of a question, which is the list rather than a walk
        // down it: there are only ever two, and the list is the question
        set(Binding::AnswerNext, &[plain(KeyCode::Tab)]);
    // w for watch: it is the row that says "tell me when it moves", and b is already back
    set(Binding::FollowThread, &[plain(KeyCode::Char('w'))]);
    // x, because every letter that means hush is spoken for: m is mute, h is half a page,
    // b is back and z folds. the lengths open in the box the row list opens them in
    set(Binding::MuteChannel, &[plain(KeyCode::Char('x'))]);
        set(Binding::MembersMore, &[plain(KeyCode::Char('n'))]);
        set(Binding::Compose, &[plain(KeyCode::Char('i'))]);
        // u for unread: the one letter left that a chat client would reach for
        set(Binding::JumpUnread, &[plain(KeyCode::Char('u'))]);
        // end is the bottom of a list, and the bottom of this one is the newest message.
        // inside the box the same key goes to the end of the line, which is the same idea
        set(Binding::Newest, &[plain(KeyCode::End)]);
        // z for a fold, which is the letter vim gave it and the one a hand reaches for
        set(Binding::Fold, &[plain(KeyCode::Char('z'))]);
        set(Binding::Search, &[plain(KeyCode::Char('/'))]);
        set(Binding::Gifs, &[plain(KeyCode::Char('g'))]);
        // capital G, next to the gif picker and just as short
        set(Binding::Stickers, &[plain(KeyCode::Char('G'))]);
        set(Binding::Voice, &[plain(KeyCode::Char('v'))]);
set(Binding::VoiceMute, &[plain(KeyCode::Char('m'))]);
        // alt+m is next to the key that mutes somebody else, and deafening is about you
        set(Binding::VoiceDeafen, &[Key { code: KeyCode::Char('m'), ctrl: false, alt: true }]);
set(Binding::VoiceLouder, &[plain(KeyCode::Char('+'))]);
set(Binding::VoiceQuieter, &[plain(KeyCode::Char('-'))]);
set(Binding::VoiceNext, &[plain(KeyCode::Char(']'))]);
set(Binding::VoicePrev, &[plain(KeyCode::Char('['))]);
set(Binding::ShareScreen, &[plain(KeyCode::Char('s'))]);
        // the two angle brackets resize the channel list, the same thing a drag on its
        // edge does, for anyone without a mouse
        set(Binding::PaneWider, &[plain(KeyCode::Char('>')), Key { code: KeyCode::Char('l'), ctrl: false, alt: true }]);
        set(Binding::PaneNarrower, &[plain(KeyCode::Char('<')), Key { code: KeyCode::Char('h'), ctrl: false, alt: true }]);
        // H for hide: the list the keys are in goes, and the same key brings it back
        set(Binding::PaneHide, &[plain(KeyCode::Char('H'))]);
        // c for the camera, one letter away from the screen share
        set(Binding::Camera, &[plain(KeyCode::Char('c'))]);
        // f for the filter, on the same side of the keyboard as the other call keys
        set(Binding::NoiseFilter, &[plain(KeyCode::Char('f'))]);
        // a for attach, because sending a file should not need a command typed out
        set(Binding::AttachFile, &[plain(KeyCode::Char('a'))]);
        set(Binding::ForumFilter, &[plain(KeyCode::Char('F'))]);
        set(Binding::PreviewBig, &[plain(KeyCode::Char('S'))]);
        set(Binding::Switcher, &[Key { code: KeyCode::Char('p'), ctrl: true, alt: false }]);
        set(Binding::Palette, &[Key { code: KeyCode::Char('k'), ctrl: true, alt: false }]);
        set(Binding::Inbox, &[Key { code: KeyCode::Char('i'), ctrl: true, alt: false }]);
        set(
            Binding::Settings,
            &[plain(KeyCode::Char(',')), Key { code: KeyCode::Char('n'), ctrl: true, alt: false }],
        );
        // C for colours: the one key that changes what all of it looks like
        set(Binding::Looks, &[plain(KeyCode::Char('C'))]);
        set(Binding::NextLook, &[plain(KeyCode::F(2))]);
        set(Binding::Help, &[plain(KeyCode::Char('?'))]);
        set(Binding::Dismiss, &[plain(KeyCode::Esc)]);
        // ctrl+l is what every terminal client uses to draw over a screen that
        // something else has written on, and the pane keys already have plain l
        set(Binding::Redraw, &[Key { code: KeyCode::Char('l'), ctrl: true, alt: false }]);
        set(Binding::Quit, &[plain(KeyCode::Char('q'))]);
        // space is free outside the composer, which is where the leader is used
        set(Binding::Leader, &[plain(KeyCode::Char(' '))]);
        // holding needs the terminal to report key releases, which the run loop asks
        // for; where that is refused the same key toggles the microphone instead
        set(
            Binding::PushToTalk,
            &[Key { code: KeyCode::Char('t'), ctrl: true, alt: false }],
        );
        // the composer's own keys: enter sends, and a line break is the two keys that
        // are enter with a modifier or the one next to it, because both are in reach
        // while typing
        set(Binding::Send, &[plain(KeyCode::Enter)]);
        set(
            Binding::Newline,
            &[
                Key { code: KeyCode::Enter, ctrl: false, alt: true },
                Key { code: KeyCode::Char('j'), ctrl: true, alt: false },
            ],
        );
        set(Binding::Complete, &[plain(KeyCode::Tab)]);
        set(Binding::SuggestNext, &[plain(KeyCode::Down)]);
        set(Binding::SuggestPrev, &[plain(KeyCode::Up)]);
        let ctrl = |ch| Key { code: KeyCode::Char(ch), ctrl: true, alt: false };
        // e for the editor, and v because that is what paste is everywhere
        set(Binding::OpenInEditor, &[ctrl('e')]);
        set(Binding::PasteClipboard, &[ctrl('v')]);
        // d and u are half a page in vim and less, and the page keys are for everybody else
        set(Binding::HalfPageDown, &[ctrl('d'), plain(KeyCode::PageDown)]);
        // pageup alone: ctrl+u is kill-line in every line editor there is, so it is the
        // box's, not the view's
        set(Binding::HalfPageUp, &[plain(KeyCode::PageUp)]);
        set(Binding::ClearInput, &[ctrl('u')]);
        // f for a favourite. a letter would be typed into the filter
        set(Binding::PinEmoji, &[ctrl('f')]);
        set(Binding::RowActions, &[plain(KeyCode::Char('.'))]);
        // these work while a message is being written too, so each has a key that is not a
        // letter. alt with an arrow is what discord has, and a terminal with panes keeps it
        let alt = |code| Key { code, ctrl: false, alt: true };
        let held = |code| Key { code, ctrl: true, alt: false };
        set(Binding::ChannelPrev, &[alt(KeyCode::Up), held(KeyCode::Up)]);
        set(Binding::ChannelNext, &[alt(KeyCode::Down), held(KeyCode::Down)]);
        set(Binding::NextUnread, &[plain(KeyCode::Char('U')), alt(KeyCode::Char('n'))]);
        set(Binding::Back, &[plain(KeyCode::Char('b')), alt(KeyCode::Left), ctrl('o')]);
        set(Binding::ViewerCopyUrl, &[plain(KeyCode::Char('y'))]);
        set(Binding::ViewerSave, &[plain(KeyCode::Char('s'))]);
        set(Binding::ViewerPlay, &[plain(KeyCode::Char('p')), plain(KeyCode::Enter)]);
        // equals is plus without the shift
        set(Binding::ZoomIn, &[plain(KeyCode::Char('+')), plain(KeyCode::Char('='))]);
        set(Binding::ZoomOut, &[plain(KeyCode::Char('-'))]);
        set(Binding::ZoomToggle, &[plain(KeyCode::Char('z'))]);
        let leader = DEFAULT_LEADER
            .iter()
            .map(|(ch, binding)| (ch.to_string(), *binding))
            .collect();
        // ctrl+x then a takes the last file off the message. a chord rather than a key of
        // its own because every plain key in the composer is text, and ctrl+backspace is
        // already delete-word everywhere else
        // a binding whose only key is a chord has no key of its own, so the file writes it
        // as an empty list and the chord table below is what runs it. done for every
        // binding rather than for the ones that happen to have a chord today, so the file
        // and the defaults can never disagree about which bindings exist
        for binding in Binding::ALL {
            bindings.entry(binding).or_default();
        }
        let mut chords = BTreeMap::new();
        chords.insert(("ctrl+x".to_owned(), 'a'), Binding::RemoveLastAttachment);
        chords.insert(("ctrl+x".to_owned(), 'c'), Binding::CopyChannelId);
        // the parts of the settings are a column once the card is wide enough, and a chord
        // puts them down the side at any width, so the two shapes can be tried against each
        // other without resizing the terminal. y, because every letter that would say what it
        // does is taken by a row of its own and a layout choice has no row to speak for it
        chords.insert(("ctrl+x".to_owned(), 'y'), Binding::SettingsParts);
        // no plain letter is left for closing a thread, so it is a chord, the way taking a
        // file off a message is: ctrl+x a is that one and ctrl+x c copies the channel
        chords.insert(("ctrl+x".to_owned(), 't'), Binding::CloseThread);
        chords.insert(("ctrl+x".to_owned(), 'h'), Binding::ArchivedThreads);
        chords.insert(("ctrl+x".to_owned(), 'r'), Binding::ReadChannel);
        // leaving a server is the one row in its list that pressing a key again cannot
        // take back, so it is a chord of its own, and it asks before it goes
        chords.insert(("ctrl+x".to_owned(), 'l'), Binding::LeaveServer);
        // the server's news is one row that says which way it stands, so the key that
        // stands for it says the same
        chords.insert(("ctrl+x".to_owned(), 'n'), Binding::ServerNews);
        // a locked thread is the one state a moderator changes from inside the thread, and
        // the list offered lock and unlock as two rows for one thing that goes both ways
        chords.insert(("ctrl+x".to_owned(), 'k'), Binding::LockThread);
        // deleting a thread is the one row in a thread's list that cannot be taken back,
        // so it asks first, the way leaving a server does
        chords.insert(("ctrl+x".to_owned(), 'd'), Binding::DeleteThread);
        // the four "close after ... of quiet" rows are lengths, so the key opens them the
        // way the hush key opens its lengths
        chords.insert(("ctrl+x".to_owned(), 'q'), Binding::QuietThread);
        // the news levels are a step of their own in the server's list, so the key opens
        // them the way the hush key opens its lengths
        chords.insert(("ctrl+x".to_owned(), 's'), Binding::ServerLevels);
        // muting somebody else in a call is the one row in the call's list a moderator
        // reaches for, and the row says which way it goes
        chords.insert(("ctrl+x".to_owned(), 'm'), Binding::ServerMute);
        // deafening is the row beside muting, and it goes both ways the same way
        chords.insert(("ctrl+x".to_owned(), 'e'), Binding::ServerDeafen);
        // taking somebody out of a call is the third row beside those two, and it is the
        // one that goes only one way
        chords.insert(("ctrl+x".to_owned(), 'o'), Binding::Disconnect);
        // ringing a call again is a dm's row and nothing else, and the call being read is
        // what it rings
        chords.insert(("ctrl+x".to_owned(), 'g'), Binding::RingAgain);
        // the pace is five lengths, so the key opens them the way the quiet ones are
        // opened rather than picking one. b and not c: c copies the channel's id already
        chords.insert(("ctrl+x".to_owned(), 'b'), Binding::ThreadPace);
        // p opens the card of the person under the keys, and your own card has no plain
        // letter left either, so it is a chord the same way
        chords.insert(("ctrl+x".to_owned(), 'p'), Binding::OwnProfile);
// f, for a pin that keeps a post at the top of its forum. the letters either side of it are
// taken, and f is the one left that says what it does
chords.insert(("ctrl+x".to_owned(), 'f'), Binding::PinPost);
// v, because every letter that spells move is spoken for: m is a server mute, o is the
// disconnect and e is a deafen, and v is the one left of the word
chords.insert(("ctrl+x".to_owned(), 'v'), Binding::MoveToRoom);
// i, for the row that says "tell me when it moves": the letters either side of it are taken and
// the news it opens is what the server's own s does one level up
chords.insert(("ctrl+x".to_owned(), 'i'), Binding::ThreadNews);
// u, for the row that says "recent mentions": every letter of the word is taken, and u is the
// one left that is not already a chord
chords.insert(("ctrl+x".to_owned(), 'u'), Binding::MentionsInbox);
        Self { bindings, leader, chords }
    }

    /// the keys that fire a binding, which may be none
    pub fn keys(&self, binding: Binding) -> &[Key] {
        self.bindings.get(&binding).map(Vec::as_slice).unwrap_or(&[])
    }

    /// the keys that fire a binding, written the way the overlay shows them
    /// write the keys back where they were read from, after one has been changed here
    pub fn save(&self, path: &std::path::Path) -> std::io::Result<()> {
        std::fs::write(path, self.to_toml())
    }

    pub fn keys_label(&self, binding: Binding) -> String {
        let labels: Vec<String> = self.keys(binding).iter().map(Key::label).collect();
        if labels.is_empty() {
            // a binding that only runs from a chord shows the chord, so a list of keys
            // never has a blank where one belongs
            return self.chord_label(binding).unwrap_or_default();
        }
        labels.join(" / ")
    }

    /// the chord that runs a binding, written the way a person presses it, if it has one
    pub fn chord_label(&self, binding: Binding) -> Option<String> {
        self.chords
            .iter()
            .find(|(_, runs)| **runs == binding)
            .map(|((prefix, letter), _)| format!("{prefix} {letter}"))
    }

    /// what the leader window answers to, by chord
    pub fn leader(&self) -> &BTreeMap<String, Binding> {
        &self.leader
    }

    /// what the letters typed after the leader so far mean
    ///
    /// a chord of one letter runs as soon as it is typed. a longer chord keeps the
    /// window open, because what has been typed so far is the start of one. anything
    /// that starts no chord is nothing, and the window says so
    pub fn leader_step(&self, typed: &str) -> LeaderStep {
        let typed = typed.trim();
        if typed.is_empty() {
            return LeaderStep::Waiting;
        }
        let mut waiting = false;
        for (chord, binding) in &self.leader {
            if chord == typed {
                return LeaderStep::Run(*binding);
            }
            if chord.starts_with(typed) {
                waiting = true;
            }
        }
        if waiting { LeaderStep::Waiting } else { LeaderStep::Nothing }
    }

    /// the key that opens a chord, if this press is one. a prefix does nothing on its own
    pub fn chord_prefix(&self, event: &KeyEvent) -> Option<String> {
        self.chords
            .keys()
            .map(|(prefix, _)| prefix)
            .find(|prefix| Key::parse(prefix).is_some_and(|key| key.matches(event)))
            .cloned()
    }

    /// what the letter after `prefix` runs, if anything
    pub fn chord(&self, prefix: &str, letter: char) -> Option<Binding> {
        self.chords.get(&(prefix.to_owned(), letter)).copied()
    }

    /// change a binding
    pub fn set(&mut self, binding: Binding, keys: Vec<Key>) {
        self.bindings.insert(binding, keys);
    }

    /// which binding this press belongs to, if any
    pub fn lookup(&self, event: &KeyEvent) -> Option<Binding> {
        self.lookup_where(event, Binding::in_lists)
    }

    /// the binding this key fires in the composer
    ///
    /// the same key can be two bindings in two places - enter opens a row out in the
    /// lists and sends a message in the box - so the place decides which one it is
    pub fn lookup_in_composer(&self, event: &KeyEvent) -> Option<Binding> {
        self.lookup_where(event, Binding::in_composer)
    }

    /// the binding this key fires while the picture viewer is up
    pub fn lookup_in_viewer(&self, event: &KeyEvent) -> Option<Binding> {
        self.lookup_where(event, Binding::in_viewer)
    }

    /// the binding this key fires in the emoji picker
    pub fn lookup_in_emoji_picker(&self, event: &KeyEvent) -> Option<Binding> {
        self.lookup_where(event, Binding::in_emoji_picker)
    }

    /// the binding this key fires inside one overlay, from the bindings that belong to it
    pub fn lookup_in_scope(&self, event: &KeyEvent, scope: &str) -> Option<Binding> {
        if scope.is_empty() {
            return None;
        }
        Binding::ALL
            .into_iter()
            .filter(|binding| binding.scopes().contains(&scope))
            .find(|binding| self.keys(*binding).iter().any(|key| key.matches(event)))
    }

    /// the first key a binding has, for a hint with no room for the others
    pub fn first_label(&self, binding: Binding) -> String {
        self.keys(binding)
            .first()
            .map(Key::label)
            .or_else(|| self.chord_label(binding))
            .unwrap_or_default()
    }

    /// the first binding in `place` that this key fires
    fn lookup_where(&self, event: &KeyEvent, place: fn(Binding) -> bool) -> Option<Binding> {
        Binding::ALL
            .into_iter()
            // a key that belongs to one overlay is read through that overlay's scope and
            // nowhere else, so it must not answer for the shared key it shares: space in the
            // poll's list ticks an answer, and space out in the lists opens the leader
            .filter(|binding| binding.scopes().is_empty())
            .filter(|binding| place(*binding))
            .find(|binding| self.keys(*binding).iter().any(|key| key.matches(event)))
    }

    /// the bindings this keymap fires twice, which means one of them never runs
    pub fn conflicts(&self) -> Vec<(Key, Binding, Binding)> {
        let mut out = Vec::new();
        for (index, first) in Binding::ALL.into_iter().enumerate() {
            for second in Binding::ALL.into_iter().skip(index + 1) {
                // two keys only clash where both can be read: enter sending a message
                // and enter opening a row are the same key in two different places
                // a key with a scope is read only inside its overlay, and there it is asked
                // before the shared table, so it does not clash with the key it shares
                if !first.scopes().is_empty() || !second.scopes().is_empty() {
                    continue;
                }
                if !((first.in_lists() && second.in_lists())
                    || (first.in_composer() && second.in_composer())
                    || (first.in_viewer() && second.in_viewer())
                    || (first.in_emoji_picker() && second.in_emoji_picker()))
                {
                    continue;
                }
                for key in self.keys(first) {
                    if self.keys(second).contains(key) {
                        out.push((*key, first, second));
                    }
                }
            }
        }
        out
    }

    /// read a keymap file over the defaults
    ///
    /// a name the file gets wrong is reported and skipped rather than failing the
    /// whole file, because one typo should not leave someone with no keys
    pub fn from_toml(text: &str) -> (Self, Vec<String>) {
        let mut keymap = Self::defaults();
        let mut warnings = Vec::new();
        let table: toml::Table = match toml::from_str(text) {
            Ok(table) => table,
            Err(err) => {
                warnings.push(format!("keymap is not valid toml, using the defaults: {err}"));
                return (keymap, warnings);
            }
        };
        for (name, value) in table {
            // the chord table: a prefix key and the letter after it, then the action
            if name == "chords" {
                let Some(chords) = value.as_table() else {
                    warnings.push(
                        "chords should be a table, like [chords] then \"ctrl+x a\" = \"remove_last_attachment\""
                            .to_owned(),
                    );
                    continue;
                };
                let mut parsed = BTreeMap::new();
                for (key, target) in chords {
                    let parts: Vec<&str> = key.split_whitespace().collect();
                    if parts.len() != 2 || parts[1].chars().count() != 1 {
                        warnings.push(format!(
                            "chords: {key} should be a key and one letter, like \"ctrl+x a\""
                        ));
                        continue;
                    }
                    if Key::parse(parts[0]).is_none() {
                        warnings.push(format!("chords: {} is not a key i know", parts[0]));
                        continue;
                    }
                    let Some(letter) = parts[1].chars().next() else {
                        continue;
                    };
                    let Some(target) = target.as_str() else {
                        warnings.push(format!("chords: {key} should name a binding"));
                        continue;
                    };
                    match Binding::from_name(target) {
                        Some(binding) => {
                            parsed.insert((parts[0].to_owned(), letter), binding);
                        }
                        None => warnings
                            .push(format!("chords: {key} names no binding called {target}")),
                    }
                }
                keymap.chords = parsed;
                continue;
            }
            // the leader's letters are their own table, since each line is a letter
            // rather than a list of keys
            if name == "leader_chords" {
                let Some(chords) = value.as_table() else {
                    warnings.push(
                        "leader_chords should be a table, like [leader_chords] then g = \"switcher\""
                            .to_owned(),
                    );
                    continue;
                };
                let mut leader = BTreeMap::new();
                for (key, target) in chords {
                    // a chord is letters with spaces between them, so "g" is one letter
                    // and "g i" is two
                    let letters: Vec<&str> = key.split_whitespace().collect();
                    let chord = letters.join(" ");
                    // an element is a letter, or a key written the way a key is written, so a
                    // chord can begin with ctrl+x or f2 and not only with a letter
                    if letters.is_empty()
                        || letters
                            .iter()
                            .any(|letter| letter.chars().count() != 1 && Key::parse(letter).is_none())
                    {
                        warnings.push(format!(
                            "leader_chords: {key} is not a key or a chord like \"g i\""
                        ));
                        continue;
                    }
                    if letters.len() > 3 {
                        warnings.push(format!("leader_chords: {key} is longer than three keys"));
                        continue;
                    }
                    let Some(target) = target.as_str() else {
                        warnings.push(format!("leader_chords: {key} should name a binding"));
                        continue;
                    };
                    match Binding::from_name(target) {
                        Some(binding) => {
                            leader.insert(chord, binding);
                        }
                        None => warnings.push(format!("leader_chords: no such binding: {target}")),
                    }
                }
                // a chord that is also the start of a longer one runs as soon as it is
                // typed, so the longer one could never be reached: that is worth saying
                // rather than leaving someone pressing keys that do nothing
                for (chord, _) in &leader {
                    if let Some(longer) = leader
                        .keys()
                        .find(|other| other.len() > chord.len() && other.starts_with(chord.as_str()))
                    {
                        warnings.push(format!(
                            "leader_chords: {chord} runs at once, so {longer} can never be typed"
                        ));
                    }
                }
                keymap.leader = leader;
                continue;
            }
            // the keys that belong to one overlay: a table per overlay, a line per binding
            if name == "scope" {
                let Some(scopes) = value.as_table() else {
                    warnings.push(
                        "scope should be a table of tables, like [scope.inbox] then forget_row = [\"delete\"]"
                            .to_owned(),
                    );
                    continue;
                };
                for (scope, entries) in scopes {
                    let Some(entries) = entries.as_table() else {
                        warnings.push(format!("scope.{scope} should be a table"));
                        continue;
                    };
                    for (name, target) in entries {
                        let Some(binding) = Binding::from_name(name) else {
                            warnings.push(format!("scope.{scope}: no such binding: {name}"));
                            continue;
                        };
                        if !binding.scopes().contains(&scope.as_str()) {
                            warnings.push(format!(
                                "scope.{scope}: {} does not belong to {scope}",
                                binding.name()
                            ));
                            continue;
                        }
                        let Some(list) = target.as_array() else {
                            warnings.push(format!("scope.{scope}: {name} should be a list of keys"));
                            continue;
                        };
                        let mut keys = Vec::new();
                        for entry in list {
                            match entry.as_str().and_then(Key::parse) {
                                Some(key) => keys.push(key),
                                None => warnings.push(format!(
                                    "scope.{scope}: {name} has a key that is not text, or not a key i know"
                                )),
                            }
                        }
                        keymap.set(binding, keys);
                    }
                }
                continue;
            }
            let Some(binding) = Binding::from_name(&name) else {
                warnings.push(format!("no such binding: {name}"));
                continue;
            };
            let Some(list) = value.as_array() else {
                warnings.push(format!("{name} should be a list of keys, like [\"ctrl+k\"]"));
                continue;
            };
            let mut keys = Vec::new();
            for entry in list {
                let Some(text) = entry.as_str() else {
                    warnings.push(format!("{name} has a key that is not text"));
                    continue;
                };
                match Key::parse(text) {
                    Some(key) => keys.push(key),
                    None => warnings.push(format!("{name}: {text} is not a key i know")),
                }
            }
            keymap.set(binding, keys);
        }
        // a box with no way out is a trap, so the key that closes one cannot be taken away
        // with nothing put in its place: the file may move it, and where it lands is checked
        // below, but it cannot leave it empty
        if keymap.keys(Binding::Dismiss).is_empty() {
            keymap.set(Binding::Dismiss, vec![Key { code: KeyCode::Esc, ctrl: false, alt: false }]);
            warnings.push("dismiss had no key of its own, so esc is back: a box with no way out is a trap".to_owned());
        }
        for (key, first, second) in keymap.conflicts() {
            warnings.push(format!(
                "{} fires both {} and {}, so {} never runs",
                key.label(),
                first.name(),
                second.name(),
                second.name()
            ));
        }
        (keymap, warnings)
    }

    /// write the keymap out as the file it is read from, with the notes that make
    /// it editable by someone who has never opened it before
    pub fn to_toml(&self) -> String {
        let mut out = String::new();
        out.push_str(
            "# janem keys\n\
             #\n\
             # one line per action, listing the keys that fire it. write a key the way\n\
             # you would say it: a character on its own, or enter, tab, esc, up, down,\n\
             # left, right, home, end, pageup, pagedown, space, backspace, delete, f1 to\n\
             # f12, with ctrl+ or alt+ in front. a capital letter is shift and that\n\
             # letter, so shift+a is written A.\n\
             #\n\
             # delete a line and that action keeps its default. set it to [] to turn it\n\
             # off. this file is read when janem starts, and again from settings (,).\n\
             # ctrl+c always quits, whatever this file says, so there is always a way out.\n",
        );
        let mut group = "";
        for binding in Binding::ALL {
            // a key that belongs to one overlay is written in that overlay's table below, not
            // among the keys that work everywhere
            if !binding.scopes().is_empty() {
                continue;
            }
            if binding.group() != group {
                group = binding.group();
                out.push_str(&format!("\n# {group}\n"));
            }
            let keys: Vec<String> = self
                .keys(binding)
                .iter()
                .map(|key| format!("\"{}\"", key.label()))
                .collect();
            out.push_str(&format!("{} = [{}]\n", binding.name(), keys.join(", ")));
        }
        out.push_str(
            "\n# the leader window: press leader, then one of these chords\n\
             # write the chord, then the action it runs. a chord is one letter, or\n\
             # several with a space between them: \"g\" is one key, \"g i\" is two. an\n\
             # empty table turns the window into a list with nothing in it.\n\
             [leader_chords]\n",
        );
        for (ch, binding) in &self.leader {
            out.push_str(&format!("\"{ch}\" = \"{}\"\n", binding.name()));
        }
        out.push_str(
            "\n# keys that open a chord: a key with ctrl+ or alt+ in front, then one letter.\n\
             # write it the same way as a key above, a space, then the letter.\n\
             [chords]\n",
        );
        for ((prefix, letter), binding) in &self.chords {
            out.push_str(&format!("\"{prefix} {letter}\" = \"{}\"\n", binding.name()));
        }
        // the keys that belong to one overlay, in that overlay's own table: a key that is only
        // read with a list open would be a lie in the table above
        let mut scopes: Vec<&str> = Binding::ALL
            .iter()
            .flat_map(|binding| binding.scopes().iter().copied())
            .collect();
        scopes.sort_unstable();
        scopes.dedup();
        if !scopes.is_empty() {
            out.push_str(
                "\n# keys that belong to one overlay, read only while it is open.\n\
                 # [scope.inbox] then delete = [\"delete\"]\n",
            );
        }
        for scope in scopes {
            out.push_str(&format!("\n[scope.{scope}]\n"));
            for binding in Binding::ALL
                .iter()
                .filter(|binding| binding.scopes().contains(&scope))
            {
                let keys: Vec<String> = self
                    .keys(*binding)
                    .iter()
                    .map(|key| format!("\"{}\"", key.label()))
                    .collect();
                out.push_str(&format!("{} = [{}]\n", binding.name(), keys.join(", ")));
            }
        }
        out
    }

    /// read the file, writing the defaults first when there is no file yet
    ///
    /// nothing here can stop janem starting: a file that cannot be read is a
    /// warning and the defaults, because a broken keymap should never be a wall
    pub fn load(path: &Path) -> Loaded {
        let mut warnings = Vec::new();
        let mut created = false;
        if !path.exists() {
            let keymap = Self::defaults();
            if let Some(dir) = path.parent() {
                if let Err(err) = std::fs::create_dir_all(dir) {
                    warnings.push(format!("could not make {}: {err}", dir.display()));
                }
            }
            match std::fs::write(path, keymap.to_toml()) {
                Ok(()) => created = true,
                Err(err) => warnings.push(format!(
                    "could not write {}: {err}, so the keys are the defaults and nothing is editable yet",
                    path.display()
                )),
            }
            return Loaded { keymap, warnings, path: path.to_path_buf(), created };
        }
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let (keymap, mut file_warnings) = Self::from_toml(&text);
                warnings.append(&mut file_warnings);
                Loaded { keymap, warnings, path: path.to_path_buf(), created }
            }
            Err(err) => {
                warnings.push(format!("could not read {}: {err}", path.display()));
                Loaded { keymap: Self::defaults(), warnings, path: path.to_path_buf(), created }
            }
        }
    }
}

/// what came back from reading the keymap file
#[derive(Debug, Clone)]
pub struct Loaded {
    /// the bindings to use
    pub keymap: Keymap,
    /// everything that was wrong with the file, in words a person can act on
    pub warnings: Vec<String>,
    /// where the file is
    pub path: PathBuf,
    /// did this run write the file for the first time
    pub created: bool,
}

/// where the keymap lives: beside the config, in the same folder janem owns
pub fn default_path() -> Option<PathBuf> {
    janem_discord::Config::default_path()
        .and_then(|config| config.parent().map(Path::to_path_buf))
        .map(|dir| dir.join("keymap.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn the_leader_letters_come_from_the_file() {
        let (keymap, warnings) =
            Keymap::from_toml("[leader_chords]\ng = \"voice\"\nz = \"nope\"\n");
        assert_eq!(keymap.leader_step("g"), LeaderStep::Run(Binding::Voice));
        // a table in the file is the whole table: no hidden defaults behind it
        assert_eq!(keymap.leader_step("i"), LeaderStep::Nothing);
        assert!(
            warnings.iter().any(|warning| warning.contains("no such binding")),
            "{warnings:?}"
        );
    }

    #[test]
    fn the_written_file_carries_the_leader_letters_and_reads_back_the_same() {
        let text = Keymap::defaults().to_toml();
        assert!(text.contains("[leader_chords]"));
        let (again, warnings) = Keymap::from_toml(&text);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(again.leader_step("g"), LeaderStep::Run(Binding::Switcher));
        assert_eq!(again.leader_step("q"), LeaderStep::Run(Binding::Quit));
        assert_eq!(
            again.keys(Binding::Leader).len(),
            Keymap::defaults().keys(Binding::Leader).len(),
            "the leader key itself is written and read like any other"
        );
    }

    #[test]
    fn a_chord_of_two_letters_waits_for_the_second_one() {
        let (keymap, warnings) = Keymap::from_toml(
            "[leader_chords]\n\"g i\" = \"inbox\"\n\"g v\" = \"voice\"\ns = \"settings\"\n",
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        // g alone starts two chords, so the window waits
        assert_eq!(keymap.leader_step("g"), LeaderStep::Waiting);
        assert_eq!(keymap.leader_step("g i"), LeaderStep::Run(Binding::Inbox));
        assert_eq!(keymap.leader_step("g v"), LeaderStep::Run(Binding::Voice));
        // a letter that starts nothing is nothing
        assert_eq!(keymap.leader_step("g z"), LeaderStep::Nothing);
        assert_eq!(keymap.leader_step("z"), LeaderStep::Nothing);
        // and a chord that is also the start of a longer one is said out loud, since
        // the longer one could never be typed
        let (_, warnings) =
            Keymap::from_toml("[leader_chords]\ng = \"inbox\"\n\"g i\" = \"voice\"\n");
        assert!(
            warnings.iter().any(|warning| warning.contains("g i can never be typed")),
            "{warnings:?}"
        );
    }

    fn press_ctrl(ch: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
    }

    #[test]
    fn a_key_that_belongs_to_one_overlay_is_read_only_there_and_written_there() {
        let keymap = Keymap::defaults();
        let delete = KeyEvent::new(KeyCode::Delete, KeyModifiers::NONE);
        assert_eq!(
            keymap.lookup_in_scope(&delete, "inbox"),
            Some(Binding::ForgetRow),
            "the inbox reads delete"
        );
        assert_eq!(
            keymap.lookup_in_scope(&delete, "palette"),
            None,
            "another overlay does not"
        );
        assert_eq!(keymap.lookup_in_scope(&delete, ""), None, "and no screen does");
        // the file puts it in the overlay's own table, not among the keys that work everywhere
        let text = keymap.to_toml();
        // forget_row is read by two lists - the inbox and the answers list - so the file writes
        // it once under each of their tables and nowhere else. this asked for one, which is the
        // count for a binding only one list reads
        assert_eq!(
            text.matches("forget_row").count(),
            2,
            "written once under each overlay that reads it: {text}"
        );
        let at = text.find("[scope.inbox]").expect("the overlay's own table");
        assert!(text[at..].contains("forget_row"), "and under that heading");
        let (back, warnings) = Keymap::from_toml(&text);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            back.lookup_in_scope(&delete, "inbox"),
            Some(Binding::ForgetRow),
            "and it is read back"
        );
    }

    #[test]
    fn a_binding_that_only_runs_from_a_chord_shows_its_chord() {
        let keymap = Keymap::defaults();
        assert_eq!(
            keymap.keys_label(Binding::RemoveLastAttachment),
            "ctrl+x a",
            "a list of keys shows the chord rather than a blank"
        );
        assert_eq!(keymap.first_label(Binding::RemoveLastAttachment), "ctrl+x a");
        // and it is still not fired by any key on its own
        assert!(keymap.keys(Binding::RemoveLastAttachment).is_empty());
    }

    #[test]
    fn every_binding_has_a_default_key() {
        let keymap = Keymap::defaults();
        let chords = &keymap.chords;
        for binding in Binding::ALL {
            let by_chord = chords.values().any(|chord| *chord == binding);
            assert!(
                !keymap.keys(binding).is_empty() || by_chord,
                "{} has no key and no chord",
                binding.name()
            );
        }
    }

    #[test]
    fn the_defaults_do_not_fight_over_a_key() {
        assert_eq!(Keymap::defaults().conflicts(), Vec::new());
    }

    #[test]
    fn a_key_is_read_the_way_it_is_written() {
        let key = Key::parse("ctrl+k").unwrap();
        assert_eq!(key, Key { code: KeyCode::Char('k'), ctrl: true, alt: false });
        assert_eq!(key.label(), "ctrl+k");

        assert_eq!(Key::parse("enter").unwrap().code, KeyCode::Enter);
        assert_eq!(Key::parse("shift+tab").unwrap().code, KeyCode::BackTab);
        assert_eq!(Key::parse("shift+tab").unwrap().label(), "shift+tab");
        assert_eq!(Key::parse("shift+a").unwrap().code, KeyCode::Char('A'));
        assert_eq!(Key::parse("A").unwrap().code, KeyCode::Char('A'));
        assert_eq!(Key::parse("?").unwrap().code, KeyCode::Char('?'));
        assert_eq!(Key::parse("space").unwrap().code, KeyCode::Char(' '));
        assert_eq!(Key::parse("f5").unwrap().code, KeyCode::F(5));
        assert_eq!(Key::parse("nonsense"), None);
        assert_eq!(Key::parse(""), None);
    }

    #[test]
    fn shift_is_folded_into_the_character() {
        let key = Key::parse("shift+a").unwrap();
        assert!(key.matches(&KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT)));
        assert!(!key.matches(&press(KeyCode::Char('a'))));
    }

    #[test]
    fn a_press_finds_its_binding() {
        let keymap = Keymap::defaults();
        assert_eq!(keymap.lookup(&press(KeyCode::Char('j'))), Some(Binding::MoveDown));
        assert_eq!(keymap.lookup(&press(KeyCode::Down)), Some(Binding::MoveDown));
        assert_eq!(keymap.lookup(&press_ctrl('k')), Some(Binding::Palette));
        assert_eq!(keymap.lookup(&press(KeyCode::Char('k'))), Some(Binding::MoveUp));
        assert_eq!(keymap.lookup(&press(KeyCode::Char('z'))), Some(Binding::Fold));
        assert_eq!(keymap.lookup(&press(KeyCode::F(9))), None);
    }

    #[test]
    fn a_file_overrides_only_what_it_names() {
        let (keymap, warnings) = Keymap::from_toml("quit = [\"ctrl+q\"]\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(keymap.keys_label(Binding::Quit), "ctrl+q");
        // everything else keeps the default
        assert_eq!(keymap.keys_label(Binding::Compose), "i");
    }

    #[test]
    fn an_empty_list_turns_a_binding_off() {
        let (keymap, warnings) = Keymap::from_toml("help = []\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(keymap.keys(Binding::Help).is_empty());
        assert_eq!(keymap.lookup(&press(KeyCode::Char('?'))), None);
    }

    #[test]
    fn a_typo_is_a_warning_not_a_wall() {
        let (keymap, warnings) = Keymap::from_toml("compse = [\"i\"]\nquit = [\"ctrl+q\"]\n");
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("compse"), "{warnings:?}");
        assert_eq!(keymap.keys_label(Binding::Quit), "ctrl+q");
    }

    #[test]
    fn a_key_nobody_knows_is_reported_and_skipped() {
        let (keymap, warnings) = Keymap::from_toml("quit = [\"ctrl+q\", \"banana\"]\n");
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("banana"), "{warnings:?}");
        assert_eq!(keymap.keys(Binding::Quit).len(), 1);
    }

    #[test]
    fn two_actions_on_one_key_is_reported() {
        let (_, warnings) = Keymap::from_toml("quit = [\"j\"]\n");
        assert!(warnings.iter().any(|warning| warning.contains("move_down")), "{warnings:?}");
    }

    #[test]
    fn the_key_that_closes_a_box_cannot_be_taken_away() {
        let (keymap, warnings) = Keymap::from_toml("dismiss = []\n");
        assert!(warnings.iter().any(|warning| warning.contains("no way out")), "{warnings:?}");
        assert_eq!(keymap.keys(Binding::Dismiss), vec![Key { code: KeyCode::Esc, ctrl: false, alt: false }], "esc is back");
    }

    #[test]
    fn broken_toml_falls_back_to_the_defaults() {
        let (keymap, warnings) = Keymap::from_toml("quit = [\n");
        assert_eq!(warnings.len(), 1);
        assert_eq!(keymap, Keymap::defaults());
    }

    #[test]
    fn the_file_it_writes_reads_back_the_same() {
        let keymap = Keymap::defaults();
        let (again, warnings) = Keymap::from_toml(&keymap.to_toml());
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(again, keymap);
    }

    #[test]
    fn a_missing_file_is_written_with_every_binding_in_it() {
        let dir = std::env::temp_dir().join(format!("janem-keymap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("keymap.toml");
        let loaded = Keymap::load(&path);
        assert!(loaded.created);
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        let text = std::fs::read_to_string(&path).unwrap();
        for binding in Binding::ALL {
            assert!(text.contains(binding.name()), "{} missing from the file", binding.name());
        }
        // and reading it back gives the same keys
        let second = Keymap::load(&path);
        assert!(!second.created);
        assert_eq!(second.keymap, Keymap::defaults());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_leader_can_draw_the_screen_again() {
        let keymap = Keymap::defaults();
        assert_eq!(keymap.leader_step("l"), LeaderStep::Run(Binding::Redraw));
        // and it is in the window, so somebody can find it without knowing it
        assert!(keymap.leader().contains_key("l"));
    }

    #[test]
    fn redrawing_is_ctrl_l_and_nothing_else_wants_it() {
        let keymap = Keymap::defaults();
        let keys = keymap.keys(Binding::Redraw);
        assert_eq!(keys.len(), 1, "one key draws the screen again");
        let key = keys[0];
        assert_eq!(key.code, KeyCode::Char('l'));
        assert!(key.ctrl && !key.alt, "ctrl+l, so it does not fight the pane keys");
        let taken = Binding::ALL
            .into_iter()
            .filter(|binding| *binding != Binding::Redraw)
            .flat_map(|binding| keymap.keys(binding).to_vec())
            .any(|other| other.code == key.code && other.ctrl == key.ctrl && other.alt == key.alt);
        assert!(!taken, "ctrl+l is already spoken for");
    }
}
