import assert from 'node:assert/strict'
import type { Page } from 'playwright-core'

// Check a specific part of a canvas in its native coordinates. The surrounding
// scene can animate while the game waits for input. Use zero to wait for a
// color to disappear.
async function waitForInk(
  page: Page, rect: [number, number, number, number], rgb: number, minimum: number, selector = 'canvas'
) {
  await page.waitForFunction(({ rect, rgb, minimum, selector }) => {
    const context = document.querySelector<HTMLCanvasElement>(selector)?.getContext('2d')
    if (!context) return false
    const { data } = context.getImageData(...rect)
    let count = 0
    for (let i = 0; i < data.length; i += 4) {
      if ((data[i] << 16 | data[i + 1] << 8 | data[i + 2]) === rgb && ++count >= minimum) return minimum > 0
    }
    return minimum === 0
  }, { rect, rgb, minimum, selector })
}

// These games draw their menus and status text into a canvas every frame.
async function waitForText(page: Page, expected: string) {
  await page.waitForFunction(expected => new Promise<boolean>(resolve => {
    const context = CanvasRenderingContext2D.prototype
    const draw = context.fillText
    context.fillText = function (...args) {
      draw.apply(this, args)
      if (String(args[0]).includes(expected)) {
        context.fillText = draw
        resolve(true)
      }
    }
  }), expected)
}

// Panzercorn draws the pink Start button and red health hearts in WebGL.
// Sample inside the animation frame before Chromium clears the drawing buffer.
async function waitForPanzercorn(page: Page, target: 'start' | 'health') {
  await page.waitForFunction(target => {
    const gl = document.querySelector('canvas')!.getContext('webgl2')!
    const pixel = new Uint8Array(4)
    const [x, y] = target === 'start' ? [472, 240] : [480, 45]
    gl.readPixels(x, y, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel)
    const [r, g, b] = pixel
    return target === 'start' ? r > 210 && g < 120 && b > 110 : r > 150 && g < 10 && b < 10
  }, target)
}

export async function interact(id: string, page: Page) {
  const text = (value: string) => page.getByText(value, { exact: true })
  switch (id) {
    case 'unicorn-mining-co': {
      // The hatch, drill and light controls fade while docked and light up on launch.
      const controls: [number, number, number, number] = [860, 517, 76, 60]
      await waitForInk(page, [20, 20, 80, 30], 0xffffff, 150)
      await waitForInk(page, controls, 0xee66ff, 0)
      await page.keyboard.press('ArrowUp')
      await waitForInk(page, controls, 0xee66ff, 150)
      break
    }

    case 'dioretsa':
      // Join with the arrow keys, then move the menu cursor from Play to Scale.
      await waitForInk(page, [430, 35, 200, 50], 0xffffff, 1000)
      await page.keyboard.press('ArrowLeft')
      await waitForInk(page, [40, 43, 16, 14], 0xffffff, 30)
      await page.keyboard.down('ArrowDown')
      await waitForInk(page, [40, 73, 16, 14], 0xffffff, 30)
      await page.keyboard.up('ArrowDown')
      break

    case 'dante':
      await text('Play').click()
      await text('Play').waitFor({ state: 'hidden' })
      await page.keyboard.press('Escape')
      await text('Play').waitFor()
      break

    case 'norman-the-necromancer':
      // Start combat from the opening story. Red health pips appear at the top left.
      await waitForInk(page, [70, 45, 260, 20], 0xf5ffe8, 100)
      await page.mouse.click(460, 288)
      await waitForInk(page, [10, 0, 24, 6], 0xb4202a, 10)
      break

    case 'soul-jumper':
      // Start the first level and check the red deaths counter.
      await waitForInk(page, [500, 90, 300, 80], 0xffffff, 200)
      await page.keyboard.press('t')
      await waitForInk(page, [0, 50, 120, 40], 0xff0000, 10)
      break

    case 'the-neatness':
      // Connect the two dots. The second puzzle adds white walls above the path.
      await waitForInk(page, [490, 500, 90, 80], 0x8cff9b, 1000, '#p')
      await page.mouse.move(304, 300)
      await page.mouse.down()
      // The game samples the pressed pointer once per frame.
      await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))))
      await page.mouse.move(656, 300, { steps: 23 })
      await waitForInk(page, [600, 270, 200, 60], 0xeaeae8, 2000, '#p')
      await page.mouse.up()
      break

    case 'charon-jr':
      // Switch from the title to the race timer in the 2D overlay.
      await waitForInk(page, [400, 70, 480, 100], 0xffffff, 100, '#oc')
      await page.keyboard.down('Enter')
      await waitForInk(page, [80, 10, 160, 80], 0xffffff, 25, '#oc')
      await page.keyboard.up('Enter')
      break

    case 'merlin-vs-alfonso':
      await text('Continue').click()
      await text('Move golden objects by dragging them.').waitFor()
      break

    case 'casual-crusade':
      // Click Play and wait for the white life counter above the board.
      await waitForInk(page, [300, 490, 40, 40], 0xffffff, 1000)
      await page.mouse.click(480, 510)
      await waitForInk(page, [10, 10, 150, 25], 0xffffff, 250)
      break

    case 'tiny-yurts':
      await text('Start').click()
      await text('Jan').waitFor()
      break

    case 'upyri':
      await text('CLICK TO START').click()
      await text('Start').click()
      await text('Start').waitFor({ state: 'detached' })
      break

    case 'castle-escape-2023':
      // Wait until the moving 3D menu is under the pointer, then enter the cell.
      await page.waitForFunction(() => document.elementFromPoint(586, 292)?.textContent === 'New game')
      await page.mouse.click(586, 292)
      await page.locator('canvas#sun').waitFor()
      break

    case '13th-floor':
      await text('Click to Start').click()
      await page.locator('#tmpl').getByText('♥').waitFor({ timeout: 20_000 })
      break

    case 'coup-ahoo':
      // Click ROLL once the curtain opens. KEEP appears to its left after rolling.
      await waitForInk(page, [600, 340, 180, 40], 0xffffff, 5000)
      await page.mouse.click(820, 490)
      await waitForInk(page, [510, 340, 120, 40], 0xffffff, 3500)
      break

    case 'ghosted':
      // Acknowledge PRESS ANY KEY, then wait through the credits for the yellow
      // prompt. Enter moves the yellow highlight to START GAME in the menu.
      await waitForInk(page, [104, 92, 8, 7], 0xffffff, 12)
      await page.keyboard.press('Enter', { delay: 100 })
      await waitForInk(page, [78, 126, 145, 10], 0xffff6d, 350)
      await page.keyboard.press('Enter', { delay: 100 })
      await waitForInk(page, [104, 111, 90, 9], 0xffff6d, 200)
      break

    case '13-steps-to-escape':
      await page.locator('body.menu').waitFor()
      // The menu enables its keyboard handlers after a 300 ms delay.
      await page.waitForTimeout(350)
      await page.keyboard.press('Enter')
      await page.locator('body.cS').waitFor() // New Game opens character customization.
      break

    case 'the-way-of-the-dodo':
      // The purple bird runs automatically. Only a jump lifts it off the floor.
      await waitForInk(page, [330, 535, 180, 35], 0xa458f8, 200)
      await page.keyboard.down('Space')
      await waitForInk(page, [260, 420, 430, 85], 0xa458f8, 200)
      await page.keyboard.up('Space')
      break

    case 'cat-survivors':
      // The blinking TAP TO START label must finish sliding into position.
      await waitForInk(page, [405, 461, 155, 30], 0xffffff, 600)
      await page.mouse.click(480, 480)
      await waitForText(page, 'LVL 1')
      break

    case 'witchcat':
      // The unskippable intro takes over 30 seconds. Wait for summer grass
      // and the round checkpoint at the witch's feet on the starting map.
      await page.waitForFunction(() => {
        const ctx = document.querySelector<HTMLCanvasElement>('#gc')!.getContext('2d')!
        const [r, g, b] = ctx.getImageData(390, 257, 1, 1).data
        return r === 228 && g === 176 && b === 0 && ctx.getImageData(444, 292, 1, 1).data[2] === 124
      }, null, { timeout: 75_000, polling: 150 })
      // As the witch walks right, the checkpoint scrolls to the left.
      await page.keyboard.down('ArrowRight')
      await waitForInk(page, [332, 272, 80, 30], 0x5a5a7c, 180, '#gc')
      await page.keyboard.up('ArrowRight')
      break

    case 'catculus':
      await waitForText(page, 'PLAY')
      await page.mouse.click(480, 440)
      await waitForText(page, 'LIVES:')
      break

    case 'non-mewtonian-cat':
      await waitForText(page, 'NON-MEWTONIAN CAT')
      await page.mouse.click(480, 290, { delay: 150 })
      await waitForText(page, '🔒')
      break

    case 'whiskers-witch-adventure':
      await text('Click to Start').click()
      await page.getByText('0 / 13').waitFor()
      break

    case 'spectral-horn':
      await page.getByRole('button', { name: /PLAY/ }).click()
      await page.locator('select').selectOption('1')
      assert.equal(await page.locator('footer b').textContent(), '2. Prismatic Party')
      break

    case 'panzercorn':
      // The first click enters desktop mode without a headset.
      await page.mouse.click(480, 300)
      await waitForPanzercorn(page, 'start')
      await page.mouse.click(480, 405, { delay: 150 })
      await waitForPanzercorn(page, 'health')
      break

    case 'huecorn':
      await waitForText(page, 'CLICK TO START')
      await page.mouse.click(480, 460)
      await waitForText(page, 'LEVEL 1')
      break

    case 'gjallarhorn':
      // Look for the text on Play, then the dialogue under the level board.
      await waitForInk(page, [183, 142, 20, 7], 0xf3ecd4, 20)
      await page.mouse.click(480, 362, { delay: 150 })
      await waitForInk(page, [142, 185, 115, 10], 0xf3ecd4, 50)
      break

    case 'prismhoof':
      await waitForText(page, 'PLAY')
      await page.keyboard.press('Enter')
      await waitForText(page, 'ENTER to begin')
      break

    default:
      throw new Error('Missing browser check for ' + id)
  }
}
