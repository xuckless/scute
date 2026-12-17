---
name: seesaw
description: Show pictures, films and web pages in the person's Seesaw terminal with the `see` command. Use when a result is easier to look at than to read (a chart you made, a screenshot, an image file, a page you built), and the terminal is Seesaw (env SEESAW=1).
---

# Showing things in Seesaw

The person's terminal is Seesaw when `SEESAW=1` is set. Seesaw puts real pictures, films and web pages in the
scrollback, and a `see` command on PATH asks for one:

```sh
see chart.png            # a picture, sized to the terminal
see demo.mp4             # a film
see https://localhost:3000
see photo.jpg --cols 40  # narrower
```

- Use it after you make or find something visual the person should look at, instead of describing it.
- Local files show at once. Web pages and remote addresses wait for the person's one click: say so.
- Without `SEESAW=1`, `see` prints nothing useful: don't call it.
