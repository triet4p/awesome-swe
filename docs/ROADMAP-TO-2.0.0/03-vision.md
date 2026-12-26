# 03 — Hai góc nhìn: người dùng và người xây awesome-swe

[Chỉ mục](README.md) · [Business case](02-business.md) · [Scope](04-scope.md)

## Phần I · Từ phía người dùng

### 1. Cài một lần, biết rõ đang cho phép điều gì

Một người đang dùng OMP trong repo có `uv`, Ruff, Pyright, pytest và một số crate Rust không nên phải học schema rule, tự chép fixture và tra mười flag trước khi biết aw-swe có giúp được gì. Họ muốn mở repo, thấy hệ thống nhận diện đúng môi trường, chọn mức can thiệp và tiếp tục làm việc.

Dưới đây là **mock giao diện đích**, không phải lệnh hiện có. `aw-swe install` trong ví dụ là bước kết nối sau khi binary đã có trên máy; không thay ngầm `aw-swe skills install` của v1.

```text
$ aw-swe install
  OMP: phát hiện profile hiện hành; có thể cài extension cho profile này
  Git: chưa thay đổi hook
  CI: không có thay đổi
  Xem các đường dẫn sẽ ghi và xác nhận từng tích hợp

$ aw-swe init
  Project       Python (uv), Rust (Cargo)
  Detected      Ruff, Pyright, pytest, Clippy
  Workflow      GitHub Actions, chưa xác nhận nguồn policy
  Profile       Balanced (đề xuất)
  Local         18 phép kiểm khả dụng, 3 cần cấu hình, 2 thiếu tool
  Protected     chưa được thiết lập — cần base được duyệt
  Automation    OMP: đã nhận handshake; Git: phát hiện hook có sẵn, chưa nối
```

Số đếm chỉ minh họa. Phát hiện tool khác với kiểm tra đúng phiên bản; copy extension khác với runtime đã nạp; policy phát hiện khác với policy đã được duyệt. Trạng thái hiển thị phải tách từng trục. Người dùng có thể dùng phần feedback local an toàn ngay, xem vì sao một khả năng chưa sẵn sàng và chỉ bật phần cần thiết. Không tự sửa CI, Git config hay toolchain của họ.

Nếu một repo chưa có cấu hình, mặc định Balanced chọn việc hữu ích không phát sinh quyền. Nếu repo đã quản lý policy, user thấy phần nào chỉ được tùy chỉnh tần suất thông báo và phần nào bắt buộc. Tùy chọn một profile không phải chọn mức tuân thủ cho chính PR của mình. Xem [phân giải policy](06-knowledge-and-policy.md).

### 2. Bốn năng lực người dùng cảm nhận được

**Guide — trước một quyết định tốn kém.** Khi được giao sửa API, agent nhận một đoạn ngắn về hợp đồng hiện hữu và consumer có khả năng bị ảnh hưởng. Nếu chưa có graph đáng tin thì nói “chưa xác định đủ consumer”, không bịa con số. Hướng dẫn không bắt agent mở năm tài liệu cho một lần đổi tên.

**Observe — trong lúc làm việc.** Khi agent đọc file, tìm reference hoặc thảo luận thiết kế, không có chuỗi lint/test. Khi sửa liên tiếp, hệ thống cập nhật phần cần xem lại. Người dùng có thể nhìn trạng thái mà không bị nhảy focus, chặn tool hoặc xuất một message vào mỗi turn.

**Verify — khi có một phiên bản đáng kiểm.** Worker bàn giao thay đổi. Hệ thống nói kết quả nào vẫn dùng được, kết quả nào thiếu và vì sao. Nếu implementation và test do hai agent khác nhau viết, integration xét phiên bản đã kết hợp chứ không cộng hai báo cáo xanh.

**Review — khi cần phán đoán.** Khi thay đổi làm mới token, máy có thể quan sát test nào chạy, endpoint nào đổi và có bằng chứng ở phạm vi nào. Câu hỏi “token cũ còn được dùng trong tình huống nào theo yêu cầu sản phẩm?” thuộc agent hoặc reviewer. Chỉ chuyển câu hỏi và căn cứ; không biến nghi vấn thành assertion sai hay tự gọi một model thứ hai.

### 3. Ví dụ cả một phiên làm việc

User: *“Tách phần xác thực khỏi service, bổ sung refresh token và viết regression test.”*

1. Main nhận quy ước liên quan đến compatibility và ranh giới module. Các rule tài liệu hay toolchain khác không được đưa vào prompt chỉ vì có sẵn trong catalog.
2. Main giao phần service cho A, phần test cho B. A được nhắc về consumer của API; B được gợi ý kiểm tra hành vi quan sát được, gồm trường hợp token bị thu hồi. Reviewer không bị gọi tự động vì có hai worker.
3. A sửa ba lần cùng một function. Trạng thái chuyển từ đã đo sang có thay đổi chưa xét; không chạy ba lượt typecheck giống nhau. Một suppression diện rộng mới có thể được nhắc sớm nếu đúng phần code và snapshot đang xét.
4. B chạy pytest. Nếu chỉ biết câu lệnh và exit code thì trạng thái là quan sát được một lượt test, chưa chứng minh đủ coverage. Nếu có report đáng tin khớp target và input, dùng lại đúng phần đó. A vừa đổi implementation sau lượt test thì hệ thống phải xét lại phụ thuộc.
5. Main nhận phần việc đã ghép. Báo cáo nêu rõ kiểm tra nào đã có và lý do chạy lại một số test. Nếu có điểm cần review độc lập, workflow phân công theo quyền đã giao.
6. Khi người dùng chỉ hỏi thêm về thiết kế, không có vòng kiểm tra toàn diện mới. Khi yêu cầu tích hợp, CI thực hiện những nghĩa vụ còn thiếu trên đúng candidate, không phụ thuộc laptop có bật OMP hay không.

[Chương OMP](09-oh-my-pi.md) đặc tả sự kiện và đường giao tiếp thật cho ví dụ này, kể cả thay đổi qua shell, mất sự kiện và worker bị thay thế.

### 4. User thấy gì khi có vấn đề?

```text
aw-swe · Cần sửa · SUP-001
  auth/service.py:84 · suppression không nêu mã lỗi trên dòng mới
  Thay đổi: bỏ nguyên nhân hoặc giới hạn vào đúng mã cần thiết.
  Phạm vi: worktree của task xác thực; chưa phải kết luận PR.
```

```text
aw-swe · Cần xem xét · TST-003
  tests/test_rotation.py kiểm tra số lần gọi repository.
  Số lần gọi có phải contract retry, hay test cần xác minh token cũ bị từ chối?
  Không tự chặn. Xem thêm: căn cứ và phạm vi đã quan sát.
```

```text
aw-swe · Chưa đo đủ · Pyright
  Không thấy executable phù hợp trong môi trường chạy đã chọn.
  Ảnh hưởng: typecheck nhóm auth chưa có bằng chứng cho integration.
  Việc tiếp theo: kiểm tra môi trường của runner; không cần sửa service vì lỗi này.
```

Lỗi thứ ba chỉ hiện lại khi nguyên nhân, phạm vi ảnh hưởng hoặc nghĩa vụ đến hạn thay đổi. Nếu còn một blocker khác thì user vẫn thấy nó. Khi giải quyết được, trạng thái đổi sang đã xử lý trên candidate cụ thể; không có thông báo chúc mừng lặp đi lặp lại. Một lượt check chưa chạy không xuất hiện dưới nhãn “không có lỗi”.

### 5. Quyền kiểm soát và quyền được giải thích

Người dùng có thể hỏi: **“Tại sao vừa chạy lại Pyright?”** Câu trả lời tốt là “`auth/models.py` đổi kiểu trả về, 3 consumer trong type root phụ thuộc vào nó; bằng chứng trước dùng phiên bản cũ”. Không đủ nếu chỉ nói “cache miss”. Cũng phải trả lời được câu hỏi ngược lại “Vì sao không chạy?” bằng một trong các lý do: không áp dụng có căn cứ, đang ghép cùng việc, chưa đến hạn, đã có bằng chứng tương đương hoặc không thể chạy.

Người dùng có thể giảm lời nhắc, xem hội chứng lặp lỗi, kiểm nguồn cấu hình hoặc tắt tích hợp local. Việc đó không xóa gate ở CI, không biến feedback đã ẩn thành đã xử lý và không sửa file của người khác. Khi ngừng dùng, người dùng phải biết phần cấu hình nào do aw-swe tạo, phần nào thuộc dự án và dữ liệu local nào có thể xóa.

### 6. Hành trình của ba loại dự án

| Dự án | Hành vi phù hợp | Dấu hiệu sản phẩm làm sai |
|---|---|---|
| Prototype cá nhân | Lightweight, hướng dẫn ngắn, kiểm tra rẻ, không dựng quy trình review khi chưa giao | Bắt tạo scope, lock và reviewer cho mọi sửa nhỏ. |
| Repo nhóm nhiều package | Balanced, mục tiêu local hẹp, fan-out khi contract đổi, tổng hợp tại PR | Chạy cả monorepo mỗi turn hoặc chỉ xét file vừa sửa dù API công khai đã đổi. |
| Production có chính sách bắt buộc | Strict, base/approval rõ, evidence có nguồn, CI cô lập, review theo authority | Cho phép user tắt gate bằng profile cá nhân hoặc coi mọi thiếu sót cài đặt là lỗi code. |

## Phần II · Từ phía developer của awesome-swe

### 7. Đầu vào là sự kiện, đầu ra là một quyết định có thể giải thích

Developer không bắt đầu tính năng mới bằng câu hỏi “thêm flag nào vào `check`?”. Họ mô tả một thay đổi được quan sát, những mệnh đề liên quan, bằng chứng nào có thể dùng, kết quả nào được chuyển tới ai và điều kiện nào buộc phải dừng. Cùng một thay đổi có thể sinh guidance local ngay bây giờ, một phép đo ở bàn giao và một gate ở integration. Logic này có một nơi thực hiện, không sao chép cho Git, CLI và OMP.

| Công việc mở rộng | Developer bổ sung | Không nên phải sửa |
|---|---|---|
| Thêm một rule code | Predicate, hợp đồng input/coverage, fixture và binding có thể giải thích | Từng handler của OMP và workflow CAS. |
| Thêm một hướng dẫn mềm | Trigger, nội dung ngắn và sâu, consumer, trường hợp không nhắc, giới hạn thẩm quyền | Exit code của `check`, scheduler LLM hoặc mã native lint. |
| Thêm một adapter tool | Cách nhận dạng tool, argv/config, target, parse, lỗi, phụ thuộc và điều kiện reuse | Quy tắc ai được chấp nhận review. |
| Thêm một runtime | Chuyển tín hiệu sang event chuẩn, khai báo capability, gửi lại feedback và xử lý hủy | Thuật toán chọn rule, phân giải policy và dữ liệu verifier. |
| Điều tra một lần bỏ sót | Replay input đã khử dữ liệu nhạy cảm, lần theo lý do chọn target và loại evidence | Dựng lại hội thoại bằng phỏng đoán hoặc dựa vào model nhớ lần trước. |

### 8. Kỳ vọng đối với việc bảo trì sản phẩm

- **Danh mục không phải kho prompt.** Mỗi record phải có người dùng thực, ngữ cảnh áp dụng và minh chứng nó thay đổi một quyết định. Rule không có consumer hoặc không có cách kiểm chứng không mặc nhiên được nâng thành gate.
- **Phần tốn kém phải nhìn thấy được.** Có thể phân rã thời gian phát hiện, lập kế hoạch, lấy snapshot, chờ queue, chạy tool và chuyển feedback. Đo riêng phần chi phí do chính aw-swe gây ra.
- **Mở rộng không tạo đặc quyền.** Plugin mới hoặc integration mới không tự có quyền đọc secret, điều khiển agent hay sửa Git. Cùng một rule không thay đổi độ nghiêm vì chuyển từ terminal sang OMP.
- **Tái hiện không cần model.** Với cùng input, policy và bằng chứng, developer đối chiếu được vì sao engine chọn một hành động. Câu trả lời LLM là dữ liệu do bên khác tạo, không phải một nhánh ngẫu nhiên nằm trong planner.
- **Suy giảm có thể hiểu được.** Khi mất engine, cache hoặc extension, các khả năng còn lại vẫn có nghĩa rõ ràng. Người dùng không phải suy xem một trạng thái xanh đến từ chạy thật, reuse hay không chạy.

Một tính năng hoàn chỉnh phải qua được cả hai góc nhìn: người sử dụng bớt một quyết định cơ học, và người phát triển chứng minh được quyết định ấy đã được hệ thống đưa ra đúng căn cứ. Nếu một tính năng chỉ chuyển thao tác từ một lệnh sang một file cấu hình khác thì chưa đạt vision này.
