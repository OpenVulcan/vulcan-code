Vulcan Code 0.1.31에서는 긴 대화와 이미지가 많은 요청의 처리를 개선하고 Alibaba Cloud Token Plan 모델 목록을 업데이트했습니다.

### 대화 및 이미지

```ui-checklist
ok | 스트리밍 답변 전체 저장 | 답변 본문이 시작된 뒤 추론 내용의 일부가 도착해도 완료된 답변이 저장됩니다. 대화를 다시 열어도 답변을 볼 수 있습니다.
ok | 도구가 읽은 시점의 이미지 유지 | 원본 파일이 나중에 바뀌어도 후속 요청과 컨텍스트 압축에서 도구가 읽은 시점의 이미지를 다시 사용할 수 있습니다.
```

### 제공업체 및 모델

```ui-checklist
ok | ChatGPT 플랜 요청 크기 사전 확인 | 전송 전에 최종 JSON이 로컬 한도인 64 MiB 이내인지 확인합니다. 한도를 넘으면 대화를 압축하거나 이미지 수를 줄이세요. HTTP 413 응답을 받으면 자동으로 재시도하지 않습니다.
ok | Token Plan에서 Qwen4 Max 사용 | Alibaba Cloud Token Plan 목록에서 별도의 Qwen4 Max Preview 항목을 제거했습니다. Preview를 사용하던 대화에서는 Qwen4 Max(`qwen4-max`)를 선택할 수 있습니다.
```
