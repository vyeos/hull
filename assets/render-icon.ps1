# Renders icon.html to hull-icon.png with a headless Chromium browser, then builds hull.ico and hull-256.png (needs Pillow).
$browser = "$env:LOCALAPPDATA\BraveSoftware\Brave-Browser\Application\brave.exe"
$png = "$PSScriptRoot\hull-icon.png"
Start-Process -Wait -FilePath $browser -ArgumentList @('--headless=new', '--disable-gpu', '--hide-scrollbars', '--default-background-color=00000000', '--window-size=1024,1024', "--screenshot=$png", "file:///$PSScriptRoot/icon.html")
python -c "from PIL import Image; im=Image.open(r'$png').convert('RGBA'); im.save(r'$PSScriptRoot\hull.ico', sizes=[(s,s) for s in (16,20,24,32,40,48,64,96,128,256)]); im.crop((100,100,924,924)).resize((256,256), Image.LANCZOS).save(r'$PSScriptRoot\hull-256.png')"
