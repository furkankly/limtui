<img src="https://raw.githubusercontent.com/furkankly/limtui/main/assets/icon.svg" width="72" />

[**limtui**](https://limtui.furkankly.dev): See and use a Limrun cloud machine or phone from your terminal, beside your agent.

## 0.1.0 - 2026-12-21

### 🚀 Features

- *(site)* Build the site with Astro as ligament's is, with a sitemap, structured data and a 404 page by @furkankly
- *(cli)* Add --version, and help as a word by @furkankly
- Paste on an iPhone through its clipboard, as Limrun's viewer does, 256 KiB at most by @furkankly
- Send held keys, Cmd shortcuts and F-keys to the machine, through kitty's keyboard protocol and in the pane by @furkankly
- Paste on a Mac through its clipboard and Cmd+V, as Limrun's viewer does by @furkankly
- Scroll a phone with the wheel, sideways too, and tap or copy a chosen element, as Limrun's viewer does by @furkankly
- *(mod)* Paint limtui's console in the pane and pass the mouse and keys back by @furkankly
- Run the console in a host's pane, told as styled rows over the pipe by @furkankly
- *(mod)* Say what the pane's buttons do under the pointer by @furkankly
- Say what a button does in the console's footer when the pointer is on it by @furkankly
- *(mod)* Open the pane on a machine Limrun's MCP server creates by @furkankly
- Name limtui at the left of the console's header, with its mark by @furkankly
- [**breaking**] Rename limview to limtui by @furkankly
- *(skill)* Add an agent skill to show the user a Limrun instance by @furkankly
- *(site)* Add one page for agents on showing their person the machine by @furkankly
- Name limview at the right of the views' footer by @furkankly
- Rotate an Android and open a web address on a desktop through the machine's API by @furkankly
- Save files to ~/Downloads/limview, and keep the build view's state in its loop by @furkankly
- Read the machine's API directly, and ask lim only for the token by @furkankly
- List a build machine's builds as Limrun's console does by @furkankly
- Follow build machines by their own stream, as Limrun's page does by @furkankly
- Show build machines as Limrun's Build logs page, with the terminal's help by @furkankly
- Add the terminal's own extras: save and follow tabs, links, notifications by @furkankly
- Add Limrun's inspector tabs: Console, device Events, Network, Perf charts, Connect by @furkankly
- Make Stats and Events say what people need, not how limview works by @furkankly
- Open a screenshot at once, and drop the view's sidebar by @furkankly
- Bring the rest of Limrun's console to limview by @furkankly
- Pinch a phone by dragging with Alt held by @furkankly
- Show the device in Limrun's console, drawn with ratatui by @furkankly
- Try sending the pixels inside the escape sequences by @furkankly
- Draw the device in Limrun's own frames, from @limrun/ui by @furkankly
- *(mod)* Move to a split where Claude Code draws no pictures in the terminal by @furkankly
- Open the view in a Rex, tmux, WezTerm or kitty split, and draw inside tmux by @furkankly
- *(mod)* Answer stream-device from the pane in a terminal by @furkankly
- *(mod)* Close the pane when the agent deletes its machine through Limrun's MCP server by @furkankly
- *(mod)* Follow the machine the agent uses by @furkankly
- *(mod)* Show a machine in a Claude Code pane by @furkankly
- Show a Limrun machine live in the terminal, with mouse and keyboard by @furkankly

### 🐛 Bug Fixes

- Build, draw and split on Linux as tested in kitty, Ghostty, WezTerm and tmux by @furkankly
- Refuse WezTerm on macOS, where it cannot show the picture, and say which terminals can by @furkankly
- *(console)* Say plain news in plain ink, so only an error is red by @furkankly
- *(screen)* Name a view's pictures in tmux by a colour of 256 and a mark, so tmux needs no 24-bit colour by @furkankly
- *(mod)* Follow the machine a create names, and stop within the hook's budget by @furkankly
- Name pictures per process, close at once on a second stop, and never overwrite a save by @furkankly
- *(input)* Let go of a paste over 1 MB, keep buttons held through a pinch, and send Menu to Android only by @furkankly
- *(link)* Count a view shown once a frame is drawn, and end only at a refusal of its own offer by @furkankly
- Stream with the machine's own token so an Android takes a paste, and wait out an early failed connection by @furkankly
- Wake the connection on a picture shown, and let nothing pile up by @furkankly
- Wait at most 3 s to end a device's log stream on closing by @furkankly
- Run every lim call in one place, and give saving a recording an end by @furkankly
- Send what the view lets go of on closing to the machine by @furkankly
- Take what waits, then turn the console once by @furkankly
- *(mod)* Open no pane for a create that failed by @furkankly
- *(mod)* Answer stream-device with Limrun's answer whatever the pane does by @furkankly
- Give the terminal back on limtui close while a view starts by @furkankly
- Tap nothing with the mouse's back and forward buttons by @furkankly
- End a viewer's video thread with its connection by @furkankly
- *(skill)* Make verify-limview's description parse as strict YAML by @furkankly
- Give the terminal back before a panic's message, so the message stays by @furkankly
- Send a large paste to a phone in pieces, and cap a desktop's typing by @furkankly
- Read an iPhone's clipboard once each time the window leaves the front by @furkankly
- Hold a view's state in one loop, with no lock by @furkankly
- Find and close views through sockets of their own, with no lock and no signals by @furkankly
- Cut an Android's picture to its screen's rounded corners by @furkankly
- Give a closing view time to save its recording, and say so in the help by @furkankly
- *(mod)* Act on a delete only where lim says it deleted, and close only the plugin's own splits by @furkankly
- Leave nothing running on the machine, and let go of what the view held by @furkankly
- Open views safely in a split, and never let typing hang by @furkankly
- End a build once, whatever a list asked before its end says by @furkankly
- Hide the Sound button for a machine that sends no sound by @furkankly
- Offer to take the machine's sound, as Limrun's viewer does by @furkankly
- Handle stale asks, recordings, pastes and tmux clicks from the review by @furkankly
- *(spec)* Specify fingers, the clipboard and reconnecting with spock by @furkankly
- Send pictures through shared memory only by @furkankly
- Open a new split when the last one was closed but its view ran on by @furkankly
- *(mod)* Close a pane whose viewer already ended on /limview close by @furkankly
- *(mod)* Follow the Windows machines Limrun's MCP server creates by @furkankly

### 🚜 Refactor

- Share one terminal shell between the machine's view and the build view by @furkankly
- Split the console into a folder of its parts by @furkankly
- Tell whether a stream will open by the answer's kind, not its words by @furkankly
- Type what a connection hears instead of tagging JSON by @furkankly
- Let the kind say whether a machine is a desktop by @furkankly
- Send what is typed to a machine one way, from a terminal or a host by @furkankly
- Drop the Windows branch from a program that builds only for Unix by @furkankly
- Pick rustls's crypto in one place by @furkankly
- Only look at machines, and leave starting and deleting them to Limrun by @furkankly
- Leave machines to Limrun, and show them where Limrun would by @furkankly

### 📚 Documentation

- Say limtui does all Limrun's console does, and list what it leaves out by @furkankly
- Show Claude driving a Windows machine in the readme and on the site by @furkankly
- Say how to install, what each machine takes, and where limtui runs by @furkankly
- *(frames)* Give the frames' licenses as their repository and models say by @furkankly
- Note each machine's paste, tried on a real Android and iPhone by @furkankly
- Check held keys and Cmd shortcuts in real kitty and on a real Mac by @furkankly
- Check the wheel and the element's actions on a real iPhone by @furkankly
- List what the pane cannot do, and verify the console over the pipe by @furkankly
- *(skill)* Open a view right after any create, by lim or Limrun's MCP tools by @furkankly
- Ask the screenshot's agent only to start an iPhone, and open the pane on it by @furkankly
- Say kitty splits once its remote control is on by @furkankly
- Start an iPhone in the picture, the agent and limtui side by side in halves by @furkankly
- Make the picture's conversation large enough to read by @furkankly
- Ask for the picture as a person would, and crop it to the panes by @furkankly
- Take the picture in a real Rex window, Claude Code beside limtui and a live iPhone by @furkankly
- Draw the mark as a terminal split in two, the agent beside the device by @furkankly
- Show an agent beside limview in one terminal in the picture by @furkankly
- *(site)* Add a short page for people, pointing agents to llms.txt by @furkankly
- *(site)* Write the page in an agent's words by @furkankly
- Make the repository limview's home instead of a website by @furkankly
- Add a README, the MIT license, and the plugin's marketplace by @furkankly
- Update the messages, the verify notes and the leftover-view check by @furkankly
- Note that macOS sends silence, to Limrun's console too by @furkankly
- Note that Limrun's console gets no Windows sound either by @furkankly
- Say Rex draws placeholder images and Claude Code is what refuses them there by @furkankly

### 🧪 Testing

- *(spec)* Let the model of giving up at once fail as it should by @furkankly
- Read skipped cells in the console preview as the other tests do by @furkankly
- Cap a machine a journey starts at 15 minutes by @furkankly
- Stop an app's log capture only from the reader that has it by @furkankly

### ⚙️ Miscellaneous Tasks

- Start limtui's releases at 0.1.0 by @furkankly
- *(ci)* Lint, test, package and release limtui as ligament does by @furkankly
- Rename to limview by @furkankly


<!-- generated by git-cliff -->
