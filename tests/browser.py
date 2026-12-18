"""Optional Playwright smoke test. Only uses isolated local services and files.
python tests/browser.py [evoagent executable] [directory for QA screenshots]
Set CHROMIUM_PATH for an existing Chromium installation.
"""
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.request import urlopen
from playwright.sync_api import sync_playwright, expect
import os
import subprocess
import sys
import time

repo=Path(__file__).resolve().parents[1]
exe=Path(sys.argv[1]).resolve() if len(sys.argv)>1 else repo/'runtime/win-x64/evoagent.exe'
out=Path(sys.argv[2]).resolve() if len(sys.argv)>2 else None
url='http://127.0.0.1:47832/'

def run(root):
    project=root/'测试工作区'
    project.mkdir()
    config=root/'config.json'
    environment={**os.environ,'EVO_CONFIG':str(config),'EVO_DATA_DIR':str(root/'data'),'CODEX_HOME':str(root/'.codex')}
    for key in ['EVO_START_BROWSER','EVO_START_ROOT','EVO_IMAGE_API_KEY','EVO_API_KEY']:
        environment.pop(key,None)
    child=subprocess.Popen([exe,'--launch'],cwd=repo,env=environment)
    try:
        for _ in range(80):
            time.sleep(.1)
            assert child.poll() is None, "Another local service is already running"
            try:
                with urlopen(url,timeout=1) as reply:
                    if b'setup-form' in reply.read():
                        break
            except OSError:
                continue
        else:
            raise RuntimeError('Setup page unavailable')
        with sync_playwright() as pw:
            browser=pw.chromium.launch(executable_path=os.getenv('CHROMIUM_PATH') or None,headless=True)
            ctx=browser.new_context(viewport={'width':1440,'height':960},accept_downloads=True)
            errors=[]
            def shot(name):
                if out:
                    out.mkdir(exist_ok=True,parents=True)
                    page.screenshot(path=out/(name+'.png'),full_page=True,animations='disabled')
            def only_local(route):
                if route.request.url.startswith((url,'file:','blob:','data:')):
                    return route.continue_()
                errors.append('unexpected request '+route.request.url)
                route.abort()
            ctx.route('**/*',only_local)
            page=ctx.new_page()
            page.on('pageerror',lambda e: errors.append(str(e)))
            page.set_default_timeout(12000)
            def st(action):return page.locator('[data-studio="'+action+'"]')
            def nav(key):page.locator('#nav [data-page="'+key+'"]').click()
            page.goto(url)
            st('sandbox').wait_for()
            shot('setup')
            st('sandbox').click()
            page.wait_for_url(url+'demo')
            page.locator('#st-goal').wait_for()
            assert not config.exists()
            shot('demo')
            page.locator('#st-goal').fill('做一个名为「深空漫游」的 37 分钟专注计时器，支持暂停、重置和主题切换')
            page.locator('#st-repair').check()
            st('plan').click()
            st('start').wait_for()
            page.locator('[data-st-task="design"]').click()
            page.locator('#st-instruction').fill('生成自适应计时器，可用键盘暂停。')
            st('save').click()
            expect(page.locator('#toast')).to_contain_text('保存')
            page.reload()
            page.locator('[data-st-task="design"]').click()
            expect(page.locator('#st-instruction')).to_have_value('生成自适应计时器，可用键盘暂停。')
            shot('draft')
            st('start').click()
            expect(page.locator('[data-st-task="logic"]')).to_have_attribute('data-state','running',timeout=6000)
            shot('running')
            page.reload()
            st('download').wait_for(timeout=20000)
            expect(page.locator('#studio')).to_contain_text('已保留界面')
            shot('delivery')
            with page.expect_download() as event:
                st('download').click()
            timer=root/'dist.html'
            event.value.save_as(timer)
            page.goto(timer.as_uri())
            expect(page.locator('#clock')).to_have_text('37:00')
            expect(page.locator('body')).to_contain_text('深空漫游')
            shot('timer')
            page.locator('#toggle').click()
            expect(page.locator('#clock')).not_to_have_text('37:00')
            page.locator('#toggle').click()
            page.locator('#reset').click()
            expect(page.locator('#clock')).to_have_text('37:00')
            page.locator('#theme').click()
            print('PASS · 无配置启动、编辑保存、并发、刷新、返工和下载后的计时器交互')
            page.goto(url)
            page.locator('#project-root').fill(str(project))
            page.locator('#setup-form button').click()
            st('real').wait_for()
            shot('home')
            page.locator('.theme-toggle').first.click()
            expect(page.locator('html')).to_have_attribute('data-theme','light')
            page.set_viewport_size({'width':390,'height':844})
            shot('mobile')
            assert page.evaluate('document.documentElement.scrollWidth<=innerWidth+1')
            page.set_viewport_size({'width':1440,'height':960})
            page.locator('.theme-toggle').first.click()
            nav('images')
            page.locator('#im-generate').click()
            page.locator('#im-download').wait_for()
            expect(page.locator('#im-preview')).to_be_visible()
            shot('images')
            with page.expect_download() as event:
                page.locator('#im-download').click()
            assert event.value.suggested_filename.endswith('.svg')
            page.locator('#im-api').click()
            expect(page.locator('#im-model')).to_have_value('gpt-image-2.6')
            nav('settings')
            page.locator('[data-rename="lead-1"]').click()
            page.locator('[data-luna-preset]').click()
            expect(page.locator('#call-model')).to_have_value('gpt-6-luna')
            expect(page.locator('#wire-preview')).to_contain_text('/v1/chat/completions')
            page.locator('#close').click()
            for key in ['overview','flow','room','logs','control','studio']:
                nav(key)
                expect(page.locator('#main')).not_to_be_empty()
            assert not errors,errors
            browser.close()
            print('PASS · 项目绑定、亮暗主题、窄屏、模拟图片下载、API 预设与旧版导航')
    finally:
        child.terminate()
        child.wait(timeout=10)

if __name__=='__main__':
    with TemporaryDirectory(prefix='evo-browser-') as tmp:
        run(Path(tmp))
