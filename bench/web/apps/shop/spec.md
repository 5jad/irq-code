# shop: products, stock and orders

The admin lists products. Users order them; an order takes from the stock.

- A product is `{"id": int, "name": str, "price": int, "stock": int}`. Prices are whole
  cents. When a product is created, the checks are, in order: the name is 1 to 100
  characters (`400 InvalidName`); the price is 1 to 1000000 (`400 InvalidPrice`); the
  stock is 0 to 1000000 (`400 InvalidStock`).
- An order is `{"id": int, "product": int, "quantity": int, "total": int}`, where
  `total` is the product's price times the quantity at the time of the order.

| Endpoint | Who | Request | Answer |
| --- | --- | --- | --- |
| `GET /products` | public | | every product |
| `POST /products` | admin | `{"name": str, "price": int, "stock": int}` | the new product |
| `GET /products/{id}` | public | | the product |
| `POST /orders` | user | `{"product": int, "quantity": int}` | the new order |
| `GET /orders` | user | | the caller's orders |
| `GET /orders/{id}` | user | | the order |

Placing an order checks, in order:

1. The quantity is 1 to 100. Otherwise `400 InvalidQuantity`.
2. The product exists. Otherwise `404 NotFound`.
3. The stock holds the quantity. Otherwise `409 OutOfStock`, and nothing changes.

Then the product's stock goes down by the quantity, in the same transaction as the
order is saved. A product or order that does not exist, and another user's order, is
`404 NotFound`.
