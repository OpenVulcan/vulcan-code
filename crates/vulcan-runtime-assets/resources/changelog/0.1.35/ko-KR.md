Vulcan Code 0.1.35에서는 긴 대화의 입력 응답성을 높이고 OpenCode Go 및 OpenDesign 모델 카탈로그를 업데이트했습니다.

### 대화

```ui-checklist
ok | 긴 대화에서 입력 지연 감소 | 대화가 대기 중일 때 초안을 자동 저장해도 전체 대화 기록을 다시 구성하지 않습니다.
```

### 모델 및 사용량

```ui-checklist
ok | OpenCode Go 모델 카탈로그 업데이트 | GLM-5.4, MiniMax M4, Qwen4 Max, Step 5 등 채팅 모델 7개를 추가하고 Go 카탈로그에서 내려간 모델을 제거했습니다.
ok | Step 5 스트림의 최종 사용량 기록 | OpenCode Go의 Step 5가 스트리밍 도중 사용량을 0으로 보고해도 마지막에 반환된 토큰 수를 기록합니다.
ok | OpenDesign 모델 카탈로그 업데이트 | MiniMax M4와 GPT-6.2, Claude Fable 5.2, Gemini 4 등의 모델 항목을 추가했습니다. 사용 가능한 모델은 계정 요금제에 따라 달라집니다.
```
