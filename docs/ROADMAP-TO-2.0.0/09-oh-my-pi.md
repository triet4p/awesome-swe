# 09 — Oh My Pi: luồng hoạt động chính từ prompt đến bàn giao

[Chỉ mục](README.md) · [State & evidence](08-state-and-evidence.md) · [Git, CI và sprint](10-git-ci-and-sprint.md)

## 1. Người dùng giao việc, không giao thêm việc vận hành aw-swe

Tình huống xuyên chương: *“Refactor authentication service, bổ sung refresh token và viết regression test.”* Main lập kế hoạch, giao A chỉnh service, B viết test. Có thể có reviewer độc lập nếu workflow giao. Extension tự quan sát phiên, cung cấp hướng dẫn, tổng hợp bằng chứng và trả vấn đề cho đúng người. Không bắt prompt của Main luôn kèm câu “sau mỗi worker hãy nhớ chạy aw-swe”.

OMP là runtime tham chiếu, không phải dependency của Rust engine. CAS là bên có thể cung cấp hợp đồng công việc, không phải API tích hợp tự có sẵn ở mọi bản OMP. Có ba thông tin khác nhau cần kết hợp:

1. **Runtime:** phiên nào đang hoạt động, agent nào thực hiện tool, loop nào vừa kết thúc?
2. **Workflow:** agent đó đang phụ trách việc gì, attempt nào hợp lệ, scope nào đã duyệt, đang đề nghị bàn giao hay thực sự đã được chấp nhận?
3. **Verifier:** nội dung cụ thể nào đã được đo, điều gì còn thiếu, biên nào cần quyết định?

Khi thiếu lớp thứ hai, lớp thứ nhất và thứ ba vẫn hỗ trợ feedback local. Không giả lập một quy trình CAS bằng việc đoán từ văn bản trả lời cuối của agent.

## 2. Tích hợp thật và phần phải xây

Nguồn API tham chiếu: [OMP Extensions](https://github.com/can1357/oh-my-pi/blob/main/docs/extensions.md), [Extension loading](https://github.com/can1357/oh-my-pi/blob/main/docs/extension-loading.md). Đây là tài liệu upstream nhánh `main`, không phải cam kết rằng mọi phiên bản OMP có cùng API. Trước phát hành phải chốt phiên bản thử, ma trận capability và hành vi khi thiếu hook. Tên CamelCase dưới đây thuộc giao thức đề xuất của aw-swe.

| Bề mặt OMP | Tín hiệu/công việc của extension | Ranh giới không được vượt |
|---|---|---|
| Factory TypeScript, `pi.on`, `pi.registerCommand` | Đăng ký handler và lệnh, chuẩn bị client | Factory chưa có đầy đủ action runtime. Không gửi message hay quét toàn repo lúc import. |
| `session_start` | `SessionStarted`: nhận dạng session, repo/worktree, handshake, đọc capability, dựng state ngắn hạn | Có thể xuất hiện ở cả subagent; không lặp bootstrap nặng cho từng child. |
| `before_agent_start` | `WorkReceived`: đề xuất context liên quan tới prompt/batch được nhận | Có thể được gọi lại trong quá trình chuẩn bị. Không dùng để tạo side effect không lặp an toàn. `reason: revive` có prompt rỗng và kết quả chuẩn bị bị bỏ; không tính là assignment mới. |
| `ctx.agent.kind`, `id`, `name`, `parentId`, `depth` | Phân biệt main/sub, xác định người nhận, tra binding với attempt | Dùng `kind` chứ không đoán từ depth hay PID. Một subagent có thể ở depth 0. Tên role không cấp quyền. |
| `before_subagent_spawn` | Ở parent: ghi thông tin spawn dự kiến; đối chiếu `spawnKey`, `parentToolCallId` và `itemIndex` khi có | Không đồng nghĩa spawn đã thành công; không phải hook completion. Không có quyền tự đổi model hay nhiệm vụ. |
| `tool_call` | Ghi intent và correlation tối thiểu khi phù hợp | Ý định không chứng minh tool đã chạy. Không lưu nguyên argv có thể chứa bí mật. |
| `tool_result` | `ToolObserved`, có thể dẫn đến `FilesChanged`; lấy evidence refs có cấu trúc | Có tool bị từ chối trước khi đến handler, lệnh nền chưa xong hoặc sửa ngoài OMP. Không xem đây là nhật ký đầy đủ. |
| `turn_end` | `TurnEnded`: gom delta, đánh dấu stale, chuyển batch nếu có việc | Không coi một lượt gọi tool là một task hoặc một commit. |
| `agent_end` | Tín hiệu loop kết thúc, cân nhắc flush và đối chiếu nguồn bàn giao | Chỉ notification; `messages` là context đang có, không phải delta. Không dựng `SubagentCompleted` chỉ từ hook này. |
| `session_stop` | `SessionStopping`: main được hỏi trước khi settle; xét nghĩa vụ đã giao tại biên này | Không chạy cho task/subagent. Không tự định nghĩa session stop là sprint complete. |
| `pi.sendMessage`, `ctx.ui.setStatus`, `ctx.ui.notify` | Chuyển feedback theo độ cấp thiết, cập nhật UI và nội dung cho agent riêng biệt | Thông báo UI không chứng minh LLM đã nhận; việc phát message không chứng minh người nhận đã sửa. |

**Phần phải tích hợp thêm:** `SubagentCompleted`, `TaskCompleted`, `IntegrationRequested` và `SprintCompleted` cần thông tin có định danh từ caller/CAS hoặc điểm tích hợp tương ứng. Việc tồn tại một hook tên gần giống không đủ. Trước khi có nguồn terminal đáng tin, chỉ flush quan sát và chuyển việc xác minh sang biên có candidate rõ ràng. Không tạo review, checkpoint hay lượt sửa tự động từ suy đoán.

## 3. Cài đặt và vòng đời extension

Đề xuất đóng gói factory TS mỏng cùng manifest tương thích và cách tìm binary đáng tin. OMP có thể nạp extension ở project `.omp/extensions`, thư mục của profile user hoặc qua plugin đã cài. Loader OMP có quy tắc riêng cho profile, `cwd`, manifest, cấu hình và thư mục; không tự dò mọi thư mục cha rồi ghi vào nơi đầu tiên tìm thấy. Tích hợp nên ưu tiên nguồn do user/operator kiểm soát. Không dùng bản TypeScript trong PR chưa tin cậy làm nền cho protected check.

Khi người dùng bật tích hợp:

1. Hiển thị đích, profile, phiên bản và thay đổi sẽ ghi. Phát hiện bản cài trùng ở user/project và hook khác đã hoạt động. Không đè bản đã được user sửa.
2. Khi runtime nạp, đăng ký handler nhẹ; `session_start` mới kiểm tra engine, revision giao thức, capability và trạng thái repo. Dùng một kết nối hoặc batch phù hợp với vòng đời đã chọn, không tạo process mới trên mỗi `tool_call`.
3. Phân biệt ba trạng thái: đã cài file, runtime đã nạp, engine đã sẵn sàng cho repo này. `skills status` v1 chỉ kiểm inventory marker, không thay bất kỳ kiểm chứng runtime nào.
4. Mỗi agent có ngữ cảnh riêng. Dùng lại phần đọc policy và index khi an toàn, nhưng tách generation, quyền đọc, người nhận và tình trạng đã gửi. Khi đổi nhánh, profile, root hay worktree, vô hiệu hóa phần state liên quan và đối chiếu lại.
5. Khi kết thúc, hủy đăng ký/lease mà extension sở hữu, đóng tài nguyên, giữ phần cần reconcile. Không hứa job nền còn sống sau khi host thoát. Mở lại phải đọc được tình trạng chưa hoàn tất mà không tạo pass giả.

## 4. Sequence: hai worker và một lần ghép

```mermaid
sequenceDiagram
    participant U as User
    participant M as Main và workflow
    participant X as Extension OMP
    participant E as Rust engine
    participant A as Worker A
    participant B as Worker B
    U->>M: Refactor auth, thêm refresh, viết test
    M->>X: Prompt và assignment nếu có
    X->>E: Context tối thiểu và policy refs
    E-->>X: Guidance về contract, phạm vi và lý do
    X-->>M: Bổ sung vào lần suy luận đang có
    M->>A: Service và rotation
    M->>B: Regression test
    par Worker A
        A->>X: Edit service nhiều lần
        X->>E: Batch thay đổi đã gom
        E-->>X: Phản hồi sớm nếu có căn cứ
        X-->>A: Chỉ phần liên quan A
    and Worker B
        B->>X: Pytest và artifact nếu có
        X->>E: Quan sát run và input
        E-->>X: Coverage, giới hạn tái dùng
    end
    A-->>M: Bàn giao phạm vi A
    B-->>M: Bàn giao phạm vi B
    M->>X: Xác nhận binding và candidate kết hợp
    X->>E: Đối chiếu các nghĩa vụ đến hạn
    E-->>X: Đã đo, phải chạy lại, còn thiếu, câu hỏi review
    X-->>M: Delta có thể xử lý
    M-->>U: Kết quả và giới hạn của thay đổi
```

Các mũi tên từ Main sang extension ở bước bàn giao biểu diễn **hợp đồng tích hợp cần xây**, không phải Main phải tự gõ lệnh hay OMP đã phát event nghiệp vụ. Dù worker trả lời theo thứ tự ngược lại, kết luận phải dựa trên candidate đã ghép và các attempt hiện hành.

## 5. Diễn giải từng giai đoạn

### 5.1. Bắt đầu phiên và nhận prompt

Mở phiên trên repo đang có thay đổi từ trước. Ghi baseline quan sát local, phân biệt phần bẩn có sẵn với nội dung do tác vụ mới tạo. Không lấy thời điểm mở session làm trusted base. Phát hiện `pyproject.toml`, tool, workflow và tình trạng binding. Nếu thiếu Pyright, nêu rõ typecheck chưa sẵn sàng, không chạy lại probe trong 20 lượt đọc file.

Khi nhận yêu cầu, ưu tiên scope, package và contract do caller cung cấp. Có thể dùng tín hiệu từ prompt để đề nghị hướng dẫn mềm; không suy nghĩa vụ bắt buộc hoặc quyết định miễn kiểm chỉ từ keyword “auth”. Nếu chưa biết consumer thật, hướng dẫn Main kiểm tra consumer trước khi đổi contract. Không tuyên bố “có 6 consumer” khi chưa có bằng chứng.

```text
aw-swe · Hướng dẫn cho task auth
- Xác định consumer của contract phát token trước khi thay chữ ký.
- Xác nhận yêu cầu với token cũ sau rotation và khi revoke.
- Giữ ranh giới domain/service theo policy đã duyệt của dự án.
```

Dòng cuối chỉ đưa vào khi thật sự có policy tương ứng. Nội dung rút gọn có refs tới tài liệu đầy đủ; không thay toàn bộ system prompt, không nhồi cả catalog. Nếu hook được gọi lại khi OMP chuẩn bị prompt, chỉ gửi một bản cho lần giao hợp lệ. Không ghi “đã giao” chỉ vì đã bắt đầu chuẩn bị rồi bị hủy.

### 5.2. Spawn, nhận vai và định tuyến

Parent tạm lưu mối liên hệ dispatch. Khi child có identity, ghép nó với assignment và attempt hiện có; nếu không ghép chắc chắn thì chỉ dùng guidance chung có thể chia sẻ. Không suy quyền đọc evidence của B từ việc A là sibling.

| Consumer | Dữ kiện cần | Nội dung ưu tiên | Không nên gửi |
|---|---|---|---|
| Main | Mục tiêu, hợp đồng công khai, ảnh hưởng liên module | Phạm vi cần kiểm, việc phải phối hợp, ai nhận blocker | Toàn bộ log của từng lần edit. |
| Worker A | Module auth, phụ thuộc, consumer, mục tiêu rotation | Tính tương thích, ranh giới dependency, vị trí vi phạm thực tế | Hướng dẫn chi tiết mock của B không liên quan A. |
| Worker B | Stage test, fixture liên quan, hành vi mong đợi | Expired/revoked token, reuse token cũ, concurrent refresh nếu contract yêu cầu | Kết luận rằng test sai chỉ vì dùng mock. |
| Reviewer được giao | Candidate cố định, diff, tiêu chí và khoảng trống evidence | Phạm vi chưa chắc chắn, câu hỏi độc lập và bằng chứng có nguồn | Kết luận PASS định sẵn hoặc raw context riêng tư của tác giả. |

Không đổi vai reviewer thành worker để tự sửa. Khi một worker bị thay thế, attempt cũ bất hoạt dù cùng tên role. Một phản hồi đến muộn không làm đóng assignment mới.

### 5.3. Chỉnh code và quan sát native tools

A đọc 10 file, tìm symbol, sửa cùng function ba lần. Không có native run do thao tác đọc. Mỗi edit thành công cập nhật generation; nếu có rename giữ path cũ và mới. Khi A thêm broad suppression ở dòng mới, predicate có thể chỉ ra vị trí trên worktree ổn định. Nếu A đã bỏ nó trước khi report về, không đưa cảnh báo cũ vào lượt kế tiếp.

B chạy `pytest` qua shell. Extension có thể biết lệnh đã đi qua tool nhưng không mặc định nắm đúng version, cwd, target hay snapshot. Nếu thiếu provenance, lưu observation có giới hạn. Nếu có report khớp và A chưa đổi implementation liên quan thì dùng được theo hợp đồng. Pipeline qua shell, process nền, editor ngoài OMP và script sinh file đều có thể gây thay đổi ngoài danh sách edit. Tại bàn giao luôn đối chiếu cây thực; watcher nếu có chỉ hỗ trợ phát hiện sớm.

### 5.4. Bàn giao từng worker

`ready_for_review` không phải `completed`. Một completion chỉ được nhận khi handle đã ghép đúng, work/attempt, scope và candidate phù hợp, không bị hủy hoặc supersede. Sự kiện trùng không được chạy lại cả pipeline. Nếu có gate trước khi nhận bàn giao, workflow phải gọi bước xét tại **điểm trước chấp nhận** hoặc khi có candidate sẵn sàng; `agent_end` sau đó không thể biến thành hook chặn hồi tố.

Ví dụ A bàn giao khi B còn viết test:

```text
Auth / A · candidate A3 · worktree
  Ruff             dùng lại bằng chứng tương đương cho service.py
  Typecheck        đo root auth vì contract trả về thay đổi
  Module graph     xét cạnh mới và đường quay lại qua repository
  Test tích hợp    chờ cây ghép với B, đến hạn trước integration
  Review           chưa có yêu cầu review độc lập tại biên A
```

Nếu phát hiện cycle mới, gửi A khi A còn đang xử lý và còn quyền sửa; nếu đã bàn giao, gửi cho Main kèm snapshot và vị trí. Không tự mở lại worker cũ. Khi cùng file bị nhiều người sửa, findings thuộc candidate chung cho tới khi có bằng chứng phân định. Không cấp PASS cá nhân trên tổng diff.

### 5.5. Ghép kết quả và review

Sau khi có test của B và implementation cuối của A, Main/CAS chốt candidate kết hợp. Planner dùng lại lint còn hiệu lực, chờ typecheck cùng input đang chạy, chạy lại test rotation nếu lần trước đo implementation cũ. Một regression có thể chỉ xuất hiện ở lúc ghép, ví dụ B viết test theo tên trường cũ nhưng A đổi return type. Hai status worker xanh không trả lời được câu hỏi đó.

Nếu có yêu cầu review, chuyển một gói nhỏ: candidate, scope, tiêu chí, finding, evidence refs và câu hỏi. Ví dụ: “Đã có test hết hạn trên tập đã xét; chưa thấy bằng chứng xử lý hai refresh đồng thời. Contract có quy định chỉ một lần thành công không?” Không nói “thiếu test” như một sự thật nếu hệ thống chưa quan sát đủ. Caller quyết định có cần reviewer độc lập. Agent chính có thể tự suy luận cho hướng dẫn thông thường; tự đánh giá không thỏa một yêu cầu độc lập.

### 5.6. Khi main chuẩn bị dừng

`session_stop` cho phép handler của main tham gia trước khi settle. Theo API upstream, yêu cầu tiếp tục dạng advisory có giới hạn, còn `decision: block` là từ chối có hiệu lực cho tới khi được cho qua hoặc người vận hành ngắt. Không dùng hard block làm cơ chế retry mặc định.

| Tình trạng | Hành vi đề nghị |
|---|---|
| Hỏi đáp, nghiên cứu, không có nghĩa vụ đến hạn | Không chạy check để kết thúc lượt. |
| User dừng giữa task hoặc chờ quyết định | Ghi pending và đưa cách tiếp tục; không ép hoàn thành task dang dở. |
| Chỉ có advisory | Hiển thị khi hữu ích, cho kết thúc, không tự tạo lượt mới. |
| Thiếu phép đo do cấu hình/môi trường | Nêu ai cần sửa và thiếu gì. Không ép model lặp một việc ngoài quyền. Quyết định hoàn thành bắt buộc vẫn chưa đạt. |
| Có blocker tại gate thực sự được giao cho lần dừng này | Trình nguyên nhân và cách tháo. Chỉ dùng khả năng block khi có quyền rõ ràng và đường thoát cho operator. Không đánh đồng ngắt phiên với chấp nhận công việc. |
| Chưa xong PR gate nhưng phiên hiện tại không phải PR gate | Main có thể kết thúc phiên với tình trạng chờ; CI vẫn kiểm độc lập. |

## 6. Kênh feedback và giao diện

- `ctx.ui.setStatus` cho trạng thái gọn, không tự tốn thêm lượt model. `ctx.ui.notify` cho thay đổi người dùng cần thấy. Nếu runtime không có UI, cung cấp report có thể đọc và chuyển phần liên quan qua kênh được hỗ trợ.
- Guidance đầu việc ưu tiên kết quả chuẩn bị ngay trong `before_agent_start`. Với finding mới trong khi làm, `pi.sendMessage(..., {deliverAs: 'nextTurn'})` có thể chuyển ở lượt kế; khi idle không bật `triggerTurn` thì không tự chạy agent. Không dùng `aside` hoặc `steer` theo thói quen vì có thể tác động luồng đang chạy.
- Không dựa vào `nextTurn` cho lệnh bắt buộc phải hoàn tất trước khi dừng vì có thể không có lượt kế. Handshake/decision tại gate có đường riêng. Nếu child đã đóng, không cố gửi message vào phiên đã hết; trả dữ kiện cho caller đủ quyền.
- Chỉ chuyển delta mới theo fingerprint + recipient + attempt; đánh dấu nguồn tin tự sinh, không xem message của extension là prompt mới. Không tự sinh vòng `finding → agent wake → stop → cùng finding`. Mỗi lời nhắc có căn cứ và hành động hoặc câu hỏi đang cần.

Ví dụ UI và các slash command **dự kiến**:

```text
aw-swe · Balanced · 4 nghĩa vụ đến hạn · 3 đã đo · 1 đang chờ
aw-swe · 1 blocker · 2 advisory · typecheck chưa đo đủ
```

| Lệnh | Câu trả lời user cần |
|---|---|
| `/swe status` | Repo, view, trạng thái kết nối, profile, hàng đợi và khoảng trống môi trường. |
| `/swe findings` | Vấn đề mới, còn tồn, đã giải quyết, scope và người cần nhận. |
| `/swe explain DEP-001` | Cạnh mới, đường tạo chu trình, nguồn policy, giới hạn graph và lý do chạy. |
| `/swe coverage` | Đòi hỏi gì, thực đo gì, chỗ nào không áp dụng, chưa có hoặc đang chờ. |
| `/swe report` | Bản tổng hợp theo candidate/biên, tham chiếu evidence và giới hạn, không dump raw secrets. |
| `/swe config` | Cấu hình hiệu lực, nguồn, khóa bị override và cách sửa. Không tự cấp quyền bằng lệnh xem. |

## 7. Tổ chức extension cho người triển khai

Cấu trúc logic đề xuất dưới `integrations/omp/`:

| Module | Trách nhiệm và giới hạn |
|---|---|
| `index.ts` | Factory, đăng ký handler và command; không chứa rule. |
| `session.ts` | Handshake, capability, scope theo session, shutdown và reconnect. |
| `events.ts` | Ánh xạ event, correlation, replay và phân biệt chuẩn bị với giao thành công. |
| `agent-context.ts` | Mapping actor ↔ assignment, quyền, parent, attempt thay thế; không tự chọn vai. |
| `change-tracker.ts` | Path hints, batch, generation, flush và yêu cầu reconcile với nguồn thật. |
| `evidence-collector.ts` | Metadata đã lọc, artifact refs, nguồn và giới hạn observation; không tự phán coverage. |
| `guidance.ts` | Cung cấp đoạn đã chọn đúng recipient, độ dài và thời điểm, xử lý revive/re-entry. |
| `feedback.ts` | Chuyển delta, chống vòng lặp và xử lý recipient không còn hoạt động. |
| `status.ts` | TUI, lệnh tra cứu và phương án không có UI. |
| `engine-client.ts` | Protocol version, batch, timeout, cancel và lỗi kết nối; không có bản sao planner. |

## 8. Ví dụ tải và tiêu chí kiểm chứng

Giả sử một task có **3 subagent, 60 turn, 150 tool call và 6 commit**. Đây là kịch bản thiết kế, không phải benchmark. Có thể có tới 150 tín hiệu tool và 60 dịp gom việc, nhưng không nên có 210 lần gọi engine nặng. Ba lần bàn giao là ba dịp *xét* nghĩa vụ; nếu một subagent chỉ review, không sinh thêm lượt lint. Một lần ghép cần kiểm tương tác; sáu commit tạo sáu điểm nhận diện lịch sử, không đương nhiên sáu full suite. Một lần xem toàn sprint chỉ có khi nhận biên sprint thật.

Hai số đích cần chứng minh trên đường tự động đã hỗ trợ: **0 lần agent phải chủ động gọi CLI aw-swe để vận hành flow thông thường**, **0 LLM riêng do aw-swe tự quản lý**. Điều này không có nghĩa chi phí token bằng 0. Phải đo guidance, retry, review và số lượt mới thật sự do tích hợp kích hoạt. Ca âm gồm mất event, hủy worker, cùng path, session revive, quyền khác nhau, công việc không sửa code, OMP không có `session_stop`, engine chết và kết quả cũ tới muộn. [Chương 14](14-validation.md) mô tả bằng chứng cần lưu.
