# 13 — Lộ trình chuyển đổi và phát hành 2.0.0

[Chỉ mục](README.md) · [Nghiên cứu](12-research-and-metrics.md) · [Nghiệm thu](14-validation.md)

## 1. Cách đọc lộ trình

Đây là chuỗi mốc kỹ thuật đề xuất, **không phải lịch giao hàng đã cam kết**. Không mốc đơn lẻ nào được gọi là “đã xong v2”. Sản phẩm hoàn chỉnh cần mọi năng lực [S01–S12](04-scope.md), bằng chứng trên đường dùng thật và đường quay lui. Không đặt ngày, người đã nhận việc, kết quả xanh hoặc tỷ lệ hoàn thành khi chưa có dữ liệu. Chưa mốc nào dưới đây được chứng nhận bằng roadmap này.

Giữ v1 làm đường kiểm soát hiện hành cho tới khi thay thế có căn cứ. Tách ba việc dễ bị gộp nhầm: cài thêm observer không thay gate; chuyển feedback không chuyển authority; chuyển authority cần phê duyệt độc lập, cặp đầu vào rõ ràng và phương án phục hồi đã thử. Không chỉnh `docs/PLAN.md` v1 hoặc tự mở sprint triển khai từ tài liệu nghiên cứu này.

```mermaid
flowchart TD
    M0[M0 Hợp đồng hiện tại và baseline] --> M1[M1 Event và snapshot]
    M0 --> M2[M2 Knowledge và cấu hình]
    M1 --> M3[M3 Planner và coverage]
    M2 --> M3
    M3 --> M4[M4 State và evidence]
    M2 --> M5[M5 OMP và trải nghiệm]
    M1 --> M5
    M4 --> M6[M6 Bàn giao, Git và CI]
    M5 --> M6
    M6 --> M7[M7 Sprint và đối chứng]
    M7 --> M8[M8 Cutover và release]
```

Các nhánh độc lập được phát triển song song sau khi chốt interface. Ví dụ UI có thể làm với observation thật trước khi mở reuse, nhưng không được tuyên bố giảm công việc lặp cho tới khi evidence và planner đã qua đối chứng. Shadow và đo hiệu năng chạy xuyên các mốc, không đợi tới mốc cuối mới phát hiện sai cơ bản.

## 2. Đầu ra và điều kiện qua từng mốc

### M0 — Khóa nghĩa các đường đang dùng, ghi baseline

**Chủ thể:** maintainer aw-swe và owner các dự án tham chiếu. **Đầu vào:** binary/catalog/fixtures, CI hiện tại, workflow CAS được cho phép và nhóm task thử.

- Kiểm kê command, argv, exit, report, nguồn policy, dữ liệu lock, connector skills, receipt phases, tool pins, môi trường hỗ trợ và consumer phụ thuộc. Phân biệt gate build của chính aw-swe với gate kiểm tra downstream.
- Lập cặp tình huống xanh/đỏ/gap/không áp dụng cho từng capability; giữ cả trường hợp plain check v1 không có Python, base thiếu catalog và audit undefined. Xác định phần so sánh được và phần muốn thay đổi có chủ ý ở lớp mới.
- Thu baseline theo [chương 12](12-research-and-metrics.md), gồm user mới, repo v1 có policy, repo nhiều ngôn ngữ, trường hợp sử dụng công cụ trực tiếp và nhiều worker. Ghi rủi ro thu thập dữ liệu và consent.

**Qua mốc khi:** có bản đồ consumer và đầu vào tái hiện, biết bộ nào là authority trong từng môi trường; có danh sách case chưa đo và nguyên nhân. Chưa bật quyết định mới trên đường merge.

### M1 — Tích hợp tự động ở chế độ quan sát

**Chủ thể:** maintainer core và adapter. **Phụ thuộc:** M0.

- Xây contract versioned cho context, worktree, event, snapshot và delivery. Thu nhận sự kiện từ OMP và Git trong vùng được phép; giữ đường CLI/CI không agent.
- Khai báo khả năng hỗ trợ theo phiên bản; nhận diện session/main/subagent, gom sự kiện, xử lý gửi lại mà không nhân đôi tác động, ghép bàn giao với đúng assignment và đối chiếu lại khi mất event. Không dựa vào một hook duy nhất hay lời kể trong transcript.
- Ghi trace tối thiểu để phân biệt công cụ thực chạy, thời gian chờ và trạng thái ứng viên. Không inject guidance, không đặt hard stop và không chạy plugin mới chỉ để shadow.

**Qua mốc khi:** có thể tái tạo chuỗi hai worker, sửa từ shell, event trùng/muộn, checkout thay đổi và host restart; giải thích được thông tin nào thiếu. Tín hiệu OMP chưa ánh xạ được không được coi là bằng chứng completion.

### M2 — Phân giải kiến thức và cấu hình theo ý định

**Chủ thể:** maintainer registry, tác giả rule và owner dự án. **Phụ thuộc:** M0.

- Phân loại record v1 vào các vai trò logic ở [chương 06](06-knowledge-and-policy.md), giữ rõ semantic hướng dẫn khác executable. Xác định ownership cho nội dung engineering so với connector và workflow CAS.
- Xây discovery chỉ đọc, profile, preview, effective policy, nguồn quyền và diagnostic. Hỗ trợ repo không cấu hình, repo đã có lock, repo mixed language và các nguồn xung đột. Không cần người dùng copy schema để bắt đầu đường local.
- Bổ sung quy trình authoring, red/green/near-miss, empty/unsupported và negative activation. Khóa cách nâng version, vô hiệu cache, deprecate và phân phối nội dung tin cậy.

**Qua mốc khi:** user có thể giải thích một rule được chọn hoặc không chọn từ report; sửa policy ở H không hạ yêu cầu của H; không có hai catalog nguồn cùng thẩm quyền. Profile đơn giản không làm biến mất chi tiết mà maintainer cần truy vết.

### M3 — Planner và thực thi đúng phạm vi

**Chủ thể:** core, verifier và adapter tool. **Phụ thuộc:** M1, M2.

- Tách decision về nghĩa vụ khỏi kế hoạch thực thi. Bắt đầu đối chứng bằng đường không cache để quy đúng nguyên nhân khi có sai khác. Dựng graph phụ thuộc, granularity từng verifier, giải thích `run/skip/defer/report_gap` và đường review/guidance.
- Thử scheduling theo cost tier, quyền và deadline. Đo riêng probe, snapshot, native invocation và parse. Thực thi cả internal, external và delegated; không tự chạy executable của candidate trên máy dev.
- Kiểm các trường hợp khó: đổi API làm ảnh hưởng consumer không đổi, graph chưa đủ, thay toolchain, plugin empty có/không có invariant toàn cây, coverage collection khác execution.

**Qua mốc khi:** mỗi nghĩa vụ có trạng thái hoặc lý do chưa thể phân loại; đối chứng cold-reference không có sai khác không giải thích được; trong shadow, không sinh lượt chạy bắt buộc trên môi trường không đủ quyền.

### M4 — Evidence, cache và concurrency

**Chủ thể:** core/state, owner trust và reviewer kỹ thuật. **Phụ thuộc:** M3.

- Đưa `reuse` và `join` vào đúng nhóm verifier có hợp đồng đủ mạnh; dùng khóa bao gồm context và coverage, không dựa riêng nội dung file. Nhập native evidence có kiểm tra nguồn; lưu rõ lý do từ chối.
- Thử SQLite local so với chi phí rebuild, concurrent reader/writer, worktree tách/chung, cancellation, lease hết hạn, stale completion, xóa cache, migration lỗi và đầy đĩa. Tách state local khỏi artifact/receipt bền vững.
- Giữ đối chứng chạy lạnh theo mẫu để phát hiện reuse sai. Không bật chia sẻ bằng chứng giữa trust domains khác nếu chưa có contract được duyệt.

**Qua mốc khi:** ca xóa cache, thay runner, đổi base, đổi một dependency và kết quả về muộn không tạo false pass; có số liệu chi phí fingerprint và khôi phục. Tắt reuse cho một verifier không làm mất khả năng chạy xác minh đầy đủ.

### M5 — Trải nghiệm OMP và phản hồi đúng người

**Chủ thể:** adapter OMP và consumer CAS. **Phụ thuộc:** M1, M2; kết nối đủ planner trước nghiệm thu tích hợp ở M6.

- Đóng gói cài đặt, kiểm tra profile/đường nạp, nâng cấp và gỡ không phá user config. Thử TUI, headless, phiên không CAS, nhiều agent, hủy/thay worker và `revive`.
- Kích hoạt guidance ngắn theo context đã duyệt, status, findings, explain, coverage, report và config. Phân biệt `nextTurn`, UI và đánh giá đồng bộ ở gate. Kiểm soát token và feedback trùng.
- Có đường rõ cho work không sửa code, lỗi ngoài quyền, thiếu capability và user chủ động dừng. Không dùng agent wake loop để khắc phục lỗi cài đặt.

**Qua mốc khi:** quan sát trực tiếp phiên OMP có thể hoàn thành flow bình thường mà agent không phải gọi aw-swe; hướng dẫn đúng đối tượng, không lộ dữ liệu giữa phiên; user nhận biết được đã cài, đã nạp và đã sẵn sàng khác nhau.

### M6 — Ghép task, Git, CI và quyền kiểm soát

**Chủ thể:** maintainer tích hợp, owner repository/CI và CAS. **Phụ thuộc:** M4, M5.

- Gắn workflow event ở đúng điểm trước chấp nhận, xác minh work/attempt, scope, reviewer và checkpoint. Đưa cây ghép vào assessment riêng. Tách task feedback chưa commit khỏi protected B/H.
- Đối chiếu commit OID, lịch sử và drift ở workflow, policy, lock, gate, plugin. Thử bỏ hook, rebase và squash. CI chạy lạnh trên trusted runner, xử lý B trước catalog, shallow history, review mismatch và input không hợp lệ.
- So báo cáo v1 và v2 **song song có thời hạn** trên cùng candidate, không yêu cầu cả hai trở thành gate mặc định vĩnh viễn. Chỉ một authority được giao cho từng nghĩa vụ ở từng thời điểm.

**Qua mốc khi:** có ca đỏ thật bị ngăn tại biên cần thiết, ca thiếu tool vẫn chưa đo, ca hợp lệ được đi tiếp; có bằng chứng CI không tin cache/approval tự khai phía candidate; reviewer và checkpoint độc lập kiểm được trên cùng candidate.

### M7 — Tổng hợp sprint và quyết định hiệu năng

**Chủ thể:** lead dự án, reviewer và maintainer. **Phụ thuộc:** M6 và dữ liệu từ M0–M6.

- Đối chiếu cùng workload theo năm chiến lược. Phân tích thời gian phản hồi, chi phí chờ, công lặp, token, misses, false positive, lỗi hạ tầng và chi phí sửa trễ. Có cả kết quả không ủng hộ giả thuyết.
- Tạo sprint report từ mốc thật, đối chiếu dữ liệu task và graph, chỉ ra tương tác chưa được xem xét. Thử nightly và báo cáo không CAS; không bịa coverage khi thiếu dữ liệu.
- Quyết định chính sách scheduling theo từng họ verifier, hỗ trợ tiến trình theo batch/session, hạn mức cache và ngưỡng chấp nhận dựa trên dữ liệu. Daemon chỉ là phương án có điều kiện, không phải nhiệm vụ mặc định buộc phải xây.

**Qua mốc khi:** có giải thích vì sao chọn tần suất từng nhóm; tiêu chí phát hành định lượng được chốt trước lượt đánh giá cuối; owner hiểu và chấp nhận trade-off cùng giới hạn đo.

### M8 — Chuyển đổi, phát hành và vận hành

**Chủ thể:** release maintainer và owner của từng integration. **Phụ thuộc:** M7 cùng bằng chứng [chương 14](14-validation.md).

- Đóng băng matrix tương thích binary, knowledge, protocol, OMP, Git, hệ điều hành và runner. Thử fresh install, upgrade từ v1, lệch version, user-modified hooks, uninstall và quay lui.
- Cập nhật hướng dẫn chính thức, reference sinh từ schema, release notes, cách xác minh nguồn gói và remediation. Không quảng cáo ví dụ trong roadmap là API đã ship trước khi kiểm tra bằng bản đóng gói thật.
- Chuyển theo từng repo/tích hợp: report-only → feedback có consent → gate mới chỉ sau approval. Xóa đường điều phối trùng khi đủ điều kiện, giữ các lane độc lập còn là contract. Đánh giá lại một mẫu sau chuyển đổi và có cơ chế quay lui không sửa lịch sử.

**Qua mốc khi:** không còn khoảng hở authority; không có đường dùng thông thường bắt agent nhớ gọi CLI; đúng sản phẩm đầy đủ được kiểm trên OMP và CI, không chỉ trên fixture riêng của Rust. Mọi giới hạn còn lại thuộc phạm vi công bố phải được xử lý, không đổi tên thành “ngoài scope” vào phút cuối.

## 3. Bảng chuyển đổi từ v1

| Hiện trạng | Đích v2 và cách chuyển | Điều kiện ngừng phần cũ |
|---|---|---|
| Main tự đọc connector và lắp command | Adapter tự lấy context, dùng engine; connector vẫn dành cho vận hành thủ công và học CLI | Chỉ gỡ lời nhắc lặp trong quy trình đã chuyển khi flow tự động đủ coverage và có đường chẩn đoán. Không xóa lane CLI vì đã có extension. |
| `rules/`, `.swe/policy.toml`, `aw-swe.lock`, tool pins, `gates.toml` | Đọc theo nghĩa đã duyệt; bổ sung preview/profile cho user. Nếu đổi layout, lập bảng ánh xạ và quy trình chuyển theo phiên bản | Chỉ thay nguồn chuẩn sau khi kiểm digest, cập nhật mọi reader/fixture và duyệt baseline mới. Không ghi đè file đã sửa tay hoặc bỏ qua xung đột. |
| Skills và marker inventory | Phân biệt connector v1, kiến thức theo ngữ cảnh, extension runtime và workflow CAS | Chỉ gỡ file có chứng cứ ownership, nội dung chưa bị user thay và consent. Không xóa legacy ngoài marker hoặc dùng marker để chứng minh runtime đã nạp. |
| `check` và JSON consumer hiện hành | Giữ contract lane cũ trong cửa sổ tương thích; giao thức event/assessment có version riêng | Nếu quyết định thay contract, chuyển mọi caller, parser, tài liệu, negative fixture và thông báo breaking change; không tồn tại hai semantics cùng tên. |
| Receipt, scope, protected review | Engine hỗ trợ thu evidence refs và đối chiếu, không tạo disposition | Không grandfather PASS. Chỉ retire format cũ khi có cách xác minh record lịch sử và cutover được owner quyết định. |
| Hook và CI do repo quản lý | Kết nối qua installer có preview; giữ protected job cũ khi chạy shadow | Chuyển required check có kiểm soát trên đúng nhánh, chứng minh job mới được yêu cầu và chạy được rồi mới gỡ job thay thế, không bỏ trống khoảng bảo vệ. |
| Kiểm tra thủ công lặp lại hoặc harness đối chứng tạm | Chuyển phần tái hiện quan trọng thành regression fixture và báo cáo release | Gỡ replay tạm/luồng chạy trùng khi đã có bằng chứng tương đương và cách tái hiện sự cố; không xóa dữ liệu kiểm toán. |

## 4. Rollback phải được thử trước cutover

**Tình huống buộc dừng:** bằng chứng reuse sai, policy tự hạ chuẩn, mất required target, lẫn repo/attempt, message lộ dữ liệu, vòng wake không dừng, hook phá workflow người dùng hoặc regression vượt hạn mức được thống nhất. Phân biệt lỗi một tối ưu với lỗi authority.

1. Khoanh vùng theo capability, verifier, profile, runtime và phiên bản. Tắt đường tối ưu/hướng dẫn bị lỗi bằng nguồn điều khiển tin cậy; không cho candidate tự tắt gate.
2. Trở lại đo độc lập không cache hoặc khôi phục gate trước đã được xác minh. Nếu chưa có đường đáng tin, giữ kết luận chưa đủ và chặn quyết định phụ thuộc, không “tạm xanh”.
3. Xác định candidate có thể đã dùng evidence lỗi. Đánh dấu không còn hiệu lực, thông báo consumer, đối chiếu lại đúng input. Lưu incident và kết quả gốc; không viết lại history, không tự revoke hay phát hành reviewer PASS thay người có quyền.
4. Với extension, ngắt delivery và gỡ phần do installer sở hữu sau consent. Với state, bỏ cache không tương thích và rebuild. Với policy đã commit, thay bằng một thay đổi do owner duyệt, không sửa âm thầm base cũ.
5. Chỉ bật lại khi có ca tái hiện, chứng cứ sửa đúng, kiểm tra các consumer liên quan và explicit approval cho biên đã đổi. Xác minh cả rollback thất bại giữa chừng không tạo khoảng trống.

## 5. Những quyết định cần chốt bằng chứng trước khi đóng băng

| Quyết định | Mặc định đề xuất | Điều cần có để thay đổi hoặc phê duyệt |
|---|---|---|
| Sở hữu extension và phân phối knowledge | Adapter tham chiếu sát aw-swe, CAS giữ workflow và role | Phân chia source, maintainer, versioning và kênh release phù hợp 85/86; nếu đổi quyền cần quyết định kế tiếp. |
| Tên lệnh và schema v2 | Giữ tên trong roadmap ở mức minh họa | Kiểm xung đột CLI, schema/compatibility review và test người dùng không cần tra field table. |
| Thời gian giữ state, trust của evidence nhập | Local, tối thiểu, không dùng cho CI trừ contract chấp nhận rõ | Mô hình dữ liệu, nhu cầu kiểm toán, threat review, khả năng thu hồi và permission. |
| `session_stop` có thể từ chối trường hợp nào | Không chặn dừng thường lệ | Chỉ gate được giao rõ, có cách operator thoát, ca môi trường hỏng và user hủy đã thử. |
| Process mode, cache, tỷ lệ lấy mẫu cold-reference và cost tier | Batch, state tái tạo được, không daemon bắt buộc | Profiling release theo cohort, độ đúng khi đồng thời, chi phí duy trì và số liệu người dùng. |
| Nền tảng, phiên bản OMP/CAS, thời hạn hỗ trợ v1 | Giữ đường hiện có cho đến khi chuyển được consumer | Ma trận nghiệm thu thực, owner release và thông báo chuyển đổi có thể thực hiện. |

Không có quyết định nào trong bảng là lý do để thu hẹp sản phẩm xuống một CLI demo. Chúng phân biệt **kết quả cần đạt** với **cơ chế cần được thử trước khi chốt**.
