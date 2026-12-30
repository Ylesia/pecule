# First steps

About ten minutes, with invented figures. You start Pécule, create the household, and use the budget, the wealth pages and one simulator.

The words in **bold** are the ones on the screen, in English.

## 1. Start Pécule

Follow [Try it (dev)](../README.md#try-it-dev) in the README. When it is ready, this command shows the setup code:

```
docker compose logs web | grep "setup code"
```

Then open <http://localhost:8000>. The page **First setup** appears.

## 2. Create the household

1. At the top, choose the language of the pages: English or French.
2. **Setup code**: paste the code.
3. **Partner 1** and **Partner 2**: for each one, a name, a user name, and a password of at least 12 characters, typed twice. Partner 1 is an administrator.
4. **French modules**: leave the three on for this tutorial.
5. Press **Create the household**, then log in as Partner 1.

This page never opens again. An administrator can change the names, the language and the modules later.

## 3. Budget: a month

First, a rent that comes back every month:

1. In the menu, open **Admin**, then **Recurring entries**, then **Add**.
2. **Category**: Rent. **Amount**: `700`. **Member**: Shared. **Frequency**: Monthly.
3. Press **Save**.

Then open **Budget** in the menu:

1. The rent waits under **To confirm**. Press **Confirm**: Pécule never counts an expected amount as paid by itself.
2. **Amount** `2000`, **Category** Salary, **For** the first partner, then **Save**.
3. **Amount** `150`, **Category** Groceries, **For** Shared, then **Save**.

Open the **Month** tab. You see:

| | |
|---|---|
| Left to live on | €1,300.00 (the income minus the rent; groceries are not a fixed cost) |
| Total credits | €2,000.00 |
| Total debits | €850.00 |
| Account balance | €1,150.00 |

## 4. Wealth: a savings book

1. In the menu, open **Wealth**, then press **Add an account**.
2. **Name**: `Savings book`. **Type**: Savings book. **Owner**: the first partner. **Tracking**: Manual balance (typed value).
3. Press **Save**, open **Wealth** again, then the account.
4. Beside **History**, press **Value**, type `5000`, then **Save**.

**Wealth** now shows a **Household total** of €5,000.00. The curve gets one point per day.

For stocks or crypto, choose **Holdings (quantity × price)** instead. Prices can be typed by hand, or [received automatically](../README.md#automatic-prices).

## 5. Loan: a simulation

1. In the menu, open **Loan**. The form already holds an invented mortgage over 20 years, at 3.60 %.
2. **Amount borrowed**: `150000`. The result changes by itself: **Monthly payment, insurance included**, €915.17.
3. To keep it, press **Save** at the top, type a **Name of the scenario**, then press **Save as a scenario**. It is then in **Saved scenarios**, where you can compare several.

**Rental** and **Income tax** work the same way. All three follow French rules and are only indicative.

## 6. Switch off what you do not need

1. Open **Admin**. Under **French modules**, untick **Rental**, then press **Save**.
2. **Rental** is now grey in the menu and its pages do not open. Nothing is deleted: tick it again to get everything back.

The language is changed on the same page, for all the users.

## And then

- Delete this trial and its data: `docker compose down --volumes`.
- Use it for real: [Install it (prod)](../README.md#install-it-prod), then [Back up](../README.md#back-up).
- Protect each account with a code from your phone: **Login security** in the menu.
- Let an AI agent read the figures: [agent.md](agent.md).
