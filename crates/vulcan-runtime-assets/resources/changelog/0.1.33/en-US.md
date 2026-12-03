Vulcan Code 0.1.33 lets you install or reinstall the built-in browser from the app, adds Step 5 and improves usage reporting, and corrects input limits for affected Qwen models.

### Built-in browser

```ui-checklist
ok | Install or reinstall the browser in the app | Open the browser page to add the component to the version you are running or reinstall an existing copy. The files take effect after verification against the signed manifest.
ok | Keep the browser when updating | After you add the browser, future app updates keep it selected. An already prepared update is rechecked against the new component selection.
```

### Models and usage

```ui-checklist
ok | Use the production release of Step 5 | Step 5 is available on StepFun’s China and international standard API and Step Plan routes. Step Plan streaming usage is tracked through the last usage report, including a separate report after the reply ends.
ok | Correct Qwen input limits | The input budget for affected Qwen models is now 983,616 tokens, matching the input ceiling with reasoning enabled.
```
