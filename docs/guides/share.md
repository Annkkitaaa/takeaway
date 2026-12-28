---
title: Sharing your notes
order: 55
summary: Draft a follow-up email, or send a meeting's notes to Slack or Zapier, and see what is sent.
---

## Open the Share menu

Open a note and click **Share** at the top. In a narrow window, the same choices are at the top of the **More** menu.

- **Email follow-up** opens a draft in your email app.
- **Send to Slack** posts to the Slack channel you connected.
- **Send to Zapier** sends to the Zap you connected.

Until you connect Slack or Zapier, the menu shows **Connect Slack** and **Connect Zapier**. Choosing one opens the **Connections** page.

Sharing needs clean notes, so **Email follow-up**, **Send to Slack** and **Send to Zapier** are grey until the note has some. **Share** is hidden while you record. For a locked note, press **View note** first.

If a note has more than one set of clean notes, Takeaway uses the one you have open. From another tab, it uses the first one.

## Draft a follow-up email

1. Open the note.
2. Click **Share**, then **Email follow-up**.
3. Read the draft in your email app, change what you like and send it yourself.

The draft has the meeting's title as its subject. It holds the clean notes, the next steps and the guests' email addresses. Your own address is left out.

If the notes are too long for the draft, Takeaway copies them so you can paste them in. If there are too many guests for the draft, their addresses are left out and Takeaway tells you to add them.

Takeaway never sends the email. You do.

## Connect Slack

You connect Slack with a link that posts to one channel. Slack calls it an incoming webhook. Your workspace may ask an admin to approve it.

1. Open **Settings**, then **Connections**.
2. Next to **Slack**, press **Connect**.
3. Choose **How to get the link** and follow Slack's page. Pick the channel you want to post to.
4. Copy the link, paste it into Takeaway and press **Save**.

The card then says **Connected to your channel link**. Connecting sends nothing.

Treat the link like a password. Anyone who has it can post to that channel.

## Connect Zapier

Zapier can pass your notes on to other apps. You need a Zapier plan that includes **Webhooks by Zapier**.

1. In Zapier, make a Zap that starts with **Webhooks by Zapier** and choose **Catch Hook**.
2. Copy the link Zapier gives you.
3. In Takeaway, open **Settings**, then **Connections**.
4. Next to **Zapier**, press **Connect**, paste the link and press **Save**.

The card then says **Connected to your hook link**. Your notes arrive in Zapier as plain text, in a field called `text`. Treat this link like a password too.

## Send a note to Slack or Zapier

1. Open the note.
2. Click **Share**, then **Send to Slack** or **Send to Zapier**.
3. Read the preview. It shows the words that will be sent.
4. Untick **Clean notes** or **Next steps** to leave them out. **Next steps** shows when the meeting has open tasks that aren't already in the notes.
5. Press **Send**, or **Cancel** to send nothing.

Takeaway says **Sent to Slack** or **Sent to Zapier** when it arrives.

If it says **Slack may have it** or **Zapier may have it**, look there before you send again. The message may have arrived even though Takeaway got no clear answer.

## What is sent, and what never is

- **Slack and Zapier** get the meeting's title, with the clean notes and next steps you leave ticked. It goes straight from your Mac to the link you connected, only when you press **Send**. It doesn't pass through our servers.
- **An email follow-up** puts the title, clean notes, next steps and guests' email addresses in a draft on your Mac. Nothing is sent until you send it.
- **The transcript, the recording and My notes** are never sent in any of these ways.

Slack or Zapier sees your internet address, and keeps what you send under its own terms.

The links you connect sit in your Mac's keychain. See [Your data and privacy](privacy.md).

## Disconnect Slack or Zapier

1. Open **Settings**, then **Connections**.
2. Press **Disconnect** next to the service.

Disconnect makes Takeaway forget the link on this Mac only. Signing out of Takeaway does the same. The link itself still works for anyone who has it, until you turn it off where you made it.

- **Slack.** Remove the app you made for the link. In Slack, open **Manage apps**, then **Installed apps**, find the app and choose **Remove app**.
- **Zapier.** Turn off or delete the Zap. Zapier says the link can take several hours to stop.

Messages you already sent stay in Slack or Zapier until you delete them there.
