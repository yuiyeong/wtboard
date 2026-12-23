# wtboard

여러 git worktree의 변경 사항을 PR 스타일 diff로 실시간 보여 주는 Mac 로컬 앱 (Tauri 2: Rust core + React UI).

- 소개·설치·사용법 (사용자용): `README.md`. 설정·화면·동작이 바뀌면 같이 갱신한다.
- 설계: `docs/draft.md`
- **진행 상황과 다음 단계: `docs/progress.md`** — 단계 작업을 시작하거나 이어갈 때 "단계" 표, 최근 단계의 절, 다음 단계 후보를 먼저 읽는다. 기존 기능을 고칠 때는 그 기능을 만든 단계의 "정한 것"과 "알려진 한계"를 찾아 읽는다. 단계를 끝내면 이 파일을 갱신한다.
- 단계별 spec·plan: `docs/superpowers/specs/`, `docs/superpowers/plans/`

## 명령

```bash
source ~/.cargo/env          # rustup 설치. 새 셸이 아니면 PATH에 cargo가 없을 수 있다
pnpm tauri dev               # 앱 실행 (ui dev server + Rust 빌드)
cargo test                   # Rust 테스트 (실제 git, 실제 FSEvents 사용)
cargo test -p wtboard-hook   # hook binary 테스트
pnpm --dir ui test           # UI 테스트 (vitest)
pnpm --dir ui build          # 타입 체크 + 번들
pnpm test                    # UI 테스트 + cargo test
pnpm tauri build             # 배포용 bundle → target/release/bundle/
scripts/fixtures.sh <dir>    # UI 확인용 fixture 레포 3개 + config.toml
WTBOARD_CONFIG=<dir>/config.toml pnpm tauri dev   # fixture로 실행
WTBOARD_PICK_FOLDER=<repo> WTBOARD_CONFIG=... pnpm tauri dev   # 설정창 `＋ Repository 추가…`가 폴더 dialog 대신 이 경로를 쓴다 (자동 확인용)
scripts/install-hook.sh      # wtboard-hook release 빌드 → ~/.wtboard/bin/
W=$PWD; cd <fixture worktree> && WTBOARD_CONFIG=<dir>/config.toml WTBOARD_HOOK_BIN=$W/target/debug/wtboard-hook claude --plugin-dir $W/plugin/wtboard -p "리뷰 코멘트 반영해 줘" --permission-mode acceptEdits   # 설치 없이 debug hook으로 첨부 확인. $W = wtboard repo root, 실행은 fixture worktree 안에서
```

plugin 설치는 사용자가 직접 한다: `claude plugin marketplace add <repo>/plugin` 후 `claude plugin install wtboard@wtboard-local`.

설정: `~/.wtboard/config.toml` (`[[repo]] path = ...`). `WTBOARD_CONFIG`로 경로를 바꿀 수 있다. 레포 목록은 설정창(`⌘,`)에서도 고친다. 없으면 레포 0개로 뜬다.

## 구조

- `crates/core`: 공용 type(`domain.rs`, `MAX_DIFF_BYTES`), 경로 정규화(`paths.rs`), git CLI 읽기 래퍼(`git/`), 변경 목록·diff·hash, 감시(`watch/`: worktree·repo·sessions watcher), worktree 상태(`worktree.rs`), 레포 하나(`repo.rs`), config 전체(`registry.rs`: `Registry::apply`가 재시작 없이 config에 맞춰 레포를 더하고 빼고 base가 바뀐 레포만 다시 연다(그대로인 레포는 같은 `Arc<Repo>`). 레포 0개도 정상. 설정창용 `check_new_repo`·`inspect_entry`), profile(`profile.rs`), PR base(`gh.rs`), base 후보 branch 목록·worktree root(`git/branches`), 창 rect 맞추기(`window_fit.rs`: 저장된 rect + 모니터 work area → 띄울 rect, `moved_by_user`. 순수 함수), 설정(`store/config`, `load_or_default`), `config.toml`의 `[[repo]]` 추가·삭제·base 변경(`store/config_edit`: `toml_edit`로 주석·다른 table 유지, 매번 새로 읽고 임시 파일 + rename)과 SQLite(config.toml 옆 `state.sqlite`, `PRAGMA user_version` = 2): 열기·migration·hook version 줄(`store/db`), 봤음 상태(`store/viewed`), 리뷰 코멘트(`store/comments`: 미전송 → 전송됨(`sent_to`, `sent_turn`) → 해결됨(`resolved_at`), `resend`로 미전송에 되돌림), 앱 설정 key-value(`store/settings`: `always_on_top`, `theme`(`dark`|`light`), `window_main`(logical rect JSON)), hook binary 경로(`store/config::hook_binary`)
- `core::review`: 코멘트 → 첨부 텍스트(markdown) `render`와 hook의 claim transaction `attach` (hook과 앱의 "마크다운으로 복사"가 같이 쓴다), 전송된 코멘트별 응답 turn `reply_turns` (그 세션의 event 중 `sent_turn` 이후 그 파일을 건드린 turn)
- `core::session`: Claude Code session 기록(`format`: 디스크 형식, `list`: session 목록·active 판정, `view`: 이번 세션·마지막 응답 diff)
- `crates/hook`: `wtboard-hook` binary. Claude Code hook이 호출해 session 기록을 쓴다 (레포는 읽기만). `prompt-submit`은 미전송 리뷰 코멘트를 `additionalContext` JSON으로 stdout에 내보내고 전송됨(`sent_turn` = 그 prompt가 연 turn)으로 바꾼다 (`[review] auto_attach_comments`, 기본 true). `version`은 `wtboard-hook <ver> schema <N>`을 찍는다 (앱이 옛 binary를 감지하는 데 쓴다)
- `plugin/wtboard`: hook 설정 plugin (`plugin/.claude-plugin/marketplace.json`)
- `crates/app`: Tauri command(`main.rs`: `list_repos`, `list_files`, `get_patch`, `set_viewed`, `list_sessions`; `comments.rs`: `list_comments`(`replyTurn` 포함)·`add_comment`·`update_comment`·`delete_comment`·`clear_sent_comments`·`copy_comments`·`mark_comments_sent`·`resolve_comment`·`unresolve_comment`·`resend_comment`)와 `worktree-changed`, `worktrees-updated`, `session-updated`, `select-worktree` event. `tray.rs`: 메뉴바 미확인 수·worktree 바로 가기·`설정…`·항상 위에, 창 닫기 = 숨기기 (Dock 클릭이 다시 연다). `hook.rs`: 시작 때 hook binary `version`을 확인해 schema가 다르면 sidebar 경고. main 창은 `tauri.conf.json`이 아니라 `setup`에서 만든다 (`SettingsStore`를 먼저 열어 저장된 theme·rect로). `window.rs`: main 창 생성·`GeometrySaver`(사용자가 옮기거나 크기를 바꾼 뒤 0.5초 모아 `window_main` 저장, 종료 때 flush). `theme.rs`: `get_settings`·`set_theme`, 창 native theme·배경색·init script, `theme-changed` event. `settings_window.rs`: 설정창(label `settings`, 560×520 고정, 하나만, 닫기 = 숨기기), `open_settings`. `menu.rs`: 기본 app menu에 `Settings…`(⌘,)를 더한다 (tray `설정…`과 같은 id). `repos.rs`: `list_repo_entries`·`list_base_candidates`·`add_repo`(폴더 dialog, `WTBOARD_PICK_FOLDER`)·`remove_repo`·`set_repo_base`. 변경은 `config_lock` 안에서 `config.toml` 쓰기 → `Registry::apply` → 다시 연 worktree마다 `worktree-changed` + `worktrees-updated` + tray 갱신
- `ui/`: React 19 + TypeScript + Vite + Tailwind 4. command 래퍼 `api.ts`, server state는 TanStack Query (`useWorktreeEvents.ts`가 `worktree-changed`·`session-updated`로 관련 query만 무효화), UI state는 zustand (`store.ts`: 선택·view·split, localStorage persist / `drafts.ts`: 쓰는 중인 코멘트, FileDiff가 다시 mount돼도 남게 / `nav.ts`: view 이동 뒤 파일 스크롤 예약). diff는 react-diff-view + refractor. theme은 `<html data-theme>`(첫 값은 Rust init script + `index.html` inline script, 이후 `useTheme.ts`가 `theme-changed`를 따른다)이고 Tailwind `dark:` variant를 여기에 묶었다 (component는 `<light class> dark:<dark class>`). `main.tsx`가 창 label로 main(`App`)과 설정창(`settings/`: `Settings.tsx` theme 스위치, `Repositories.tsx` 레포 목록)을 고른다. 순수 로직은 `lib/`에 두고 vitest로 test, component는 실제 앱 screenshot으로 확인

## 지켜야 할 것

- 앱은 레포에 아무것도 쓰지 않는다. 모든 git 호출은 `Git` 래퍼를 거친다 (`GIT_OPTIONAL_LOCKS=0`, `diff.autoRefreshIndex=false` 등). `crates/core/tests/read_only.rs`가 `.git/index` 불변을 검증한다.
- `config.toml`은 설정창의 추가·삭제·base 변경 때만 쓴다. parse에 실패하는 파일에는 쓰지 않는다. 쓸 때마다 파일을 새로 읽고 그 entry만 고친다.
- 변경 판단은 `git status`가 아니라 파일별 diff hash.
- 파일 diff는 화면에 보일 때만 계산한다.
- 테스트를 먼저 쓴다 (실패 확인 → 구현 → 통과).
