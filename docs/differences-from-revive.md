# Differences from Revive Adserver

Features and delivery decisions follow Revive. This is where reoxide Ad Server deliberately does something
else. Left out on purpose: plugins, XML-RPC and other third-party APIs, languages other than
English, and importing a Revive database.

## Choosing ads

- Ads of a contract level that gets no room in an oversold zone no longer reduce the share of higher
  levels. They still get the requests that higher levels cannot use.
- With an eCPM selection rate of 0, Revive shows no remnant campaign that competes by eCPM. Here
  their weights decide.
- Probabilities of remnant eCPM campaigns and "minimum impressions per day" never influence delivery
  in Revive, so they are left out.
- With the checks for direct selection turned off, caps and rules are skipped. Campaigns that have
  ended, ads excluded on the page and insecure creatives still are not shown.
- Schedules count for planning in rule sets too. A rule "hour or something else" counts as open
  outside the hour. Forecasts for campaigns that end during a day stop at their end.
- An email zone shows one banner of a campaign, because nobody could tell which one was clicked.
  Copies of banners and campaigns are not linked to email zones.
- Daily targets for clicks and conversions are planned with the campaign's own ratios of the last 30
  days.
- There is no switch that turns all rules off, and no balancing of weights between servers.
- A request may name 20 alternatives, 10 path names and 50 terms, in at most 1000 bytes.

## Delivery rules

- "Version is not" compares versions. In Revive it always matches. Versions are compared part by
  part.
- Regular expressions have no lookaround and no backreferences.
- Browsers and systems are named with the rules of uap-core, which npm keeps up to date. Windows is
  known by name (XP, Vista, 7, 8.1, 10, 11), and versions before 7 compare as in Revive.
- Chromium browsers keep the full version of themselves and of the system out of the user agent:
  Windows 11 says it is 10, and Android 10. The asynchronous tag asks the browser for them, so rules
  on them only see the real versions there.
- City rules offer "is any of" and "is none of". IP rules also take networks and IPv6.
- A banner whose rules cannot be read, or refer to a rule set that is missing, is not shown.

## Tags

- Click links are signed, and a wrong signature is refused, whatever the validity of links. Links to
  an ad that has stopped answer 404. Links in emails and image tags are not signed, as the tag never
  changes: they only count for a zone that has the ad, and only lead to the ad's own destination.
- Destinations may contain values of the page, which Revive leaves out. These may fill in the rest of
  an address, but not decide whose it is.
- Links of image tags name their zone, so they work without cookies if the zone has one ad.
- The script of asynchronous tags is apart from the code of a zone, as a page needs it only once. It
  fills all zones with one request.
- Asynchronous tags give an ad without a size the size of its zone, or make the frame as high as the
  ad. Revive gives it no height at all.
- Zone tags inside an HTML banner are loaded by the browser. Both ads are counted.
- The layer style "geocities" is called "window".
- Click destinations can be phone numbers, mail addresses and links to apps, but nothing that a browser
  would run.
- There is no `ax.php`, which answers in XML.
- Browsers block popups that open when a page is left, and `resize` for iframes only works on the host
  of the ad server. Both are the same in Revive.
- No ads are served on the host of the admin if it has one of its own.

## Counting

- Impressions, clicks, conversions and revenue stay with the campaign that got them, also when a banner
  is moved or deleted later. In Revive they move along or are lost, and the campaign delivers them
  again.
- A new price is for every interval that maintenance has not completed yet, as in Revive. Completed
  intervals keep theirs, also for events that arrive late.
- The length of the operation interval can be set in the admin until something has been counted.
  After that it is fixed, as statistics, forecasts and the shares of a fixed price depend on it.
  Revive has it only in its configuration file.
- Statistics show a conversion on the day of the interval it is counted in, as the rest of its row.
  In timezones that are half an hour off the intervals this can be the day before its time.
- Conversions in the same second as their click or view count.
- Conversions of the last minute wait for the next maintenance, as their values may still arrive.
- Basket values and numbers of items above 10 billion are ignored.
- A request with several fallback zones counts once: for the zone that delivers, or as one blank
  request of the first zone. Revive counts a blank request of the first zone for each alternative
  that has no ad.
- Each kind of entry has a cookie of its own. Together they stay below the size that proxies accept.
  The oldest entries go first.
- Safari sends no cookies to other websites, so conversions cannot be attributed there. This is the
  same in Revive.
- `X-Forwarded-For` is only believed from the configured proxies. Anonymised IPv6 addresses keep 48
  bits.

## Video

- VAST 3.0, without RTMP. Text overlays are sent as HTML.
- `{logurl}` is empty in overlays, as the player already counts the view. Revive counts it twice.
- The same ad can play twice in one break, as in Revive. `block=1` prevents it.
- `rewind`, `closeLinear` and `close` replace events that VAST does not know, and `skip` is counted.

## Campaigns and banners

- A paused campaign stays paused until somebody activates it, also on its first day.
- A moved banner follows the zones of its new campaign and loses its companion.
- A campaign that moves to another advertiser loses its trackers.
- Uploads are PNG, GIF, JPEG, WebP, AVIF, SVG and HTML5 archives. Videos are MP4 or WebM, uploaded or by
  address. Revive only takes addresses. Files that no banner uses are deleted after a day.
- Uploaded files are in an S3 bucket behind a CDN. Revive keeps them in a folder, on an FTP server or in
  the database.
- Rule sets belong to one website, or to all websites of a manager.
- A tracker has at most one unique variable, and variables cannot have names the tag itself uses.

## Admin

- Managers, advertisers and websites need neither a contact nor an email address, unless the advertiser
  gets reports.
- Rules about places are only offered if there is a database for them.
- Nobody works without a second factor: a passkey or an authenticator app.
- The setup in the browser needs a link from the log of the server. Databases and storage are
  configured outside of it.
- A timezone that nobody has chosen is taken from the browser of the first person who logs in, unless
  campaigns have dates already. The event log, maintenance and last logins are shown in the timezone
  of whoever looks at them, everything else in the one of the account.
- The probabilities of a zone are the ones delivery uses.
- Advertisers do not see rules and codes in the audit log.
- Statistics offer eCPM, eCPC and eCPS. Direct selection, and deleted banners, zones and websites, have
  rows of their own. Rows by week have no columns by day.
- All exports are Excel files. Conversion reports hold up to 200,000 conversions.
- The home page counts today too, and compares it with the same time a week ago. "Last 7 days" in the
  statistics are complete days, as in Revive.
- The delivery report compares yesterday up to the same hour, and lists running campaigns without
  statistics too.
- Maintenance has pages for priorities and the cache. Settings about PHP, plugins, updates, FTP and
  storage in files do not exist.
- Only managers generate codes for direct selection. Administrators switch to a manager first.
- A campaign can be linked to email zones too, as long as only one of its banners fits.
- A tracker that moves to another advertiser loses its campaigns.
- The editor for HTML banners shows the code. Revive's visual editor is off by default.
- New items have no name until somebody gives them one.
- Banners have a preview everywhere. There are no preferences for it, nor for the names of columns.
- The name can be changed, but there is no own logo, header or footer.
- The audit trail and the start page cannot be turned off.
- Each address gets one warning per maintenance run. The event log goes back 100 days.
