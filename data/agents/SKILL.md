---
name: scute
description: Show pictures, films and web pages in the person's Scute terminal with the `see` command. Use when a result is easier to look at than to read (a chart you made, a screenshot, an image file, a page you built), and the terminal is Scute (env SCUTE=1).
---

# Showing things in Scute

The person's terminal is Scute when `SCUTE=1` is set. Scute puts real pictures, films and web pages in the
scrollback, and a `see` command on PATH asks for one:

```sh
see chart.png            # a picture, sized to the terminal
see demo.mp4             # a film
see https://localhost:3000
see photo.jpg --cols 40  # narrower
```

- Use it after you make or find something visual the person should look at, instead of describing it.
- Local files show at once. Web pages and remote addresses wait for the person's one click: say so.
- Without `SCUTE=1`, `see` prints nothing useful: don't call it.
