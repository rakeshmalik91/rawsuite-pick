# TODO list

---

* Pick feature, enhancements, fixes from here.
* Only for AGENTS: Do not add any new details here. only use this for checking/unchecking the TODO list. Or any correction, if required

---

### 04-12-2026

- [ ] To check if we can store culling data directly in exif or metadata of the image. does it violate any standardization? may it cause file to corrupt?
- [ ] Make app startup faster (at least when opened with a single image in params)
- [ ] from settings, associate fodler context menu item "Open with RawSuite Pick"

### 30-11-2026

- [x] make Pick & Develop dockable in system tray, so thay can be switched between easily
- [x] make Pick support videos as well
- [x] make the fullscreen dock movable for both apps (Pick & Develop)
- [x] make swipe to navigate disabled by default and add toggle for it inside settings for both apps (Pick & Develop)

### 28-11-2026

- [x] harden tests + add tests for any bugs that have been patched, for regression

- [x] support export image, with same parameters available in RawSuite-Develop. persist selected settings
- [x] export should save the full resolution of ARW. exported image color looks dull, make it match the preview.
- [x] ui fixes
  - [x] move next image button to right edge of the bar
  - [x] not persisting right panel sections collpsed states (it was fixed earlier, but not working anymore)
  - [x] stars not getting rendered

- [x] fullscreen mode
  - [x] let the image take fullscreen, make the whole fullscreen ui friendly for touch screen like share screen with an ipad. less and big buttons, with all unnecessary things removed
  - [x] make all panels and bars floating and dockable

---

### 26-11-2026

- [x] not sure what the boxed section is on ui, not rendered correctly
- [x] star dropdown not rendering stars
- [x] text and buttons are overlapping on toolbar. make buttons minimal, icon only where possible, but large, touch screen friendly
- [x] default app to maximized window
- [x] create user profile in user home. store window size, position, maximized or not, state of every bars or panels, last opened folders etc.
- [x] stop opening command prompt when opening from release exe
- [x] add fullscreen mode
- [x] left/right swipe to move next/prev image
- [x] in memory/gpu stats section, show image/thumbnail load time with progressbar as well